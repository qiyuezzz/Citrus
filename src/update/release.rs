//! 查询 GitHub Releases 最新版本，匹配发行版安装包并完成流式下载与 SHA-256 校验。

use std::{
    cmp::Ordering,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::OnceLock,
    time::{Duration, Instant},
};

use reqwest::{StatusCode, Url};
use serde_json::Value;
use tokio::sync::mpsc::UnboundedSender;

use super::sha256::Sha256;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const RELEASES_PAGE_URL: &str = "https://github.com/qiyuezzz/EchoPlayer/releases/latest";
const LATEST_RELEASE_API_URL: &str =
    "https://api.github.com/repos/qiyuezzz/EchoPlayer/releases/latest";
const MAX_PACKAGE_BYTES: u64 = 128 * 1024 * 1024;
const MAX_CHECKSUMS_BYTES: usize = 64 * 1024;
const ALLOWED_GITHUB_HOSTS: [&str; 5] = [
    "api.github.com",
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
    "github-releases.githubusercontent.com",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Option<String>,
}

impl Version {
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        let without_v = trimmed
            .strip_prefix('v')
            .or_else(|| trimmed.strip_prefix('V'))
            .unwrap_or(trimmed);
        let without_build = without_v
            .split_once('+')
            .map_or(without_v, |(head, _)| head);
        let (core, pre) = match without_build.split_once('-') {
            Some((core, pre)) if !pre.is_empty() => (core, Some(pre.to_owned())),
            Some((core, _)) => (core, None),
            None => (without_build, None),
        };
        let mut parts = core.split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next()?.parse().ok()?;
        let patch = parts.next()?.parse().ok()?;
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            major,
            minor,
            patch,
            pre,
        })
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self.major, self.minor, self.patch).cmp(&(other.major, other.minor, other.patch)) {
            Ordering::Equal => match (&self.pre, &other.pre) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => compare_prerelease(a, b),
            },
            non_eq => non_eq,
        }
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn compare_prerelease(a: &str, b: &str) -> Ordering {
    let mut parts_a = a.split('.');
    let mut parts_b = b.split('.');
    loop {
        match (parts_a.next(), parts_b.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(sa), Some(sb)) => {
                let ord = match (sa.parse::<u64>(), sb.parse::<u64>()) {
                    (Ok(na), Ok(nb)) => na.cmp(&nb),
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    (Err(_), Err(_)) => sa.cmp(sb),
                };
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackageFormat {
    Rpm,
    Deb,
    Unknown,
}

impl PackageFormat {
    pub fn detect() -> Self {
        if let Ok(content) = fs::read_to_string("/etc/os-release") {
            let detected = Self::detect_from_os_release(&content);
            if detected != Self::Unknown {
                return detected;
            }
        }
        let has_rpm = Path::new("/usr/bin/rpm").exists();
        let has_deb = Path::new("/usr/bin/dpkg").exists();
        match (has_rpm, has_deb) {
            (true, false) => Self::Rpm,
            (false, true) => Self::Deb,
            _ => Self::Unknown,
        }
    }

    pub fn detect_from_os_release(content: &str) -> Self {
        let mut id = None;
        let mut id_like = None;
        for line in content.lines() {
            let trimmed = line.trim();
            if let Some(val) = trimmed.strip_prefix("ID=") {
                id = Some(unquote_os_release(val));
            } else if let Some(val) = trimmed.strip_prefix("ID_LIKE=") {
                id_like = Some(unquote_os_release(val));
            }
        }
        for value in [id.as_deref(), id_like.as_deref()].into_iter().flatten() {
            for token in value.split_whitespace() {
                match token.to_ascii_lowercase().as_str() {
                    "fedora" | "rhel" | "centos" | "rocky" | "almalinux" | "opensuse"
                    | "opensuse-tumbleweed" | "opensuse-leap" | "suse" | "ol" => return Self::Rpm,
                    "debian" | "ubuntu" | "linuxmint" | "pop" | "elementary" | "kali" | "zorin" => {
                        return Self::Deb;
                    }
                    _ => {}
                }
            }
        }
        Self::Unknown
    }

    pub fn extension(self) -> Option<&'static str> {
        match self {
            Self::Rpm => Some(".rpm"),
            Self::Deb => Some(".deb"),
            Self::Unknown => None,
        }
    }

    pub fn install_command(self, path: &Path) -> Option<String> {
        let escaped = path.to_string_lossy().replace('\'', "'\\''");
        match self {
            Self::Rpm => Some(format!("sudo dnf install '{escaped}'")),
            Self::Deb => Some(format!("sudo apt install '{escaped}'")),
            Self::Unknown => None,
        }
    }
}

fn unquote_os_release(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        trimmed[1..trimmed.len() - 1].to_owned()
    } else {
        trimmed.to_owned()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseAsset {
    pub name: String,
    pub download_url: String,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub version: Version,
    pub tag: String,
    pub title: String,
    pub notes: String,
    pub html_url: String,
    pub published_date: Option<String>,
    pub package_asset: Option<ReleaseAsset>,
    pub checksums_asset: Option<ReleaseAsset>,
    pub package_format: PackageFormat,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckOutcome {
    UpToDate {
        current: String,
        latest_tag: Option<String>,
    },
    Available(ReleaseInfo),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadStage {
    Downloading,
    Verifying,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadProgress {
    pub downloaded: u64,
    pub total: Option<u64>,
    pub stage: DownloadStage,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadedPackage {
    pub path: PathBuf,
    pub verified_sha256: bool,
    pub install_command: Option<String>,
}

pub fn allowed_github_url(raw: &str) -> bool {
    let Ok(url) = Url::parse(raw) else {
        return false;
    };
    if url.scheme() != "https"
        || url.port_or_known_default() != Some(443)
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return false;
    }
    url.host_str()
        .is_some_and(|host| ALLOWED_GITHUB_HOSTS.contains(&host))
}

pub fn safe_asset_filename(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 160
        && name != "."
        && name != ".."
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'+' | b'~'))
}

fn arch_tokens(arch: &str) -> &'static [&'static str] {
    match arch {
        "x86_64" => &["x86_64", "amd64"],
        "aarch64" => &["aarch64", "arm64"],
        _ => &[],
    }
}

pub fn select_package_asset(
    assets: &[ReleaseAsset],
    format: PackageFormat,
    arch: &str,
) -> Option<ReleaseAsset> {
    let ext = format.extension()?;
    let matching: Vec<&ReleaseAsset> = assets
        .iter()
        .filter(|asset| {
            asset.name.to_ascii_lowercase().ends_with(ext)
                && safe_asset_filename(&asset.name)
                && allowed_github_url(&asset.download_url)
        })
        .collect();
    if matching.is_empty() {
        return None;
    }
    let tokens = arch_tokens(arch);
    if !tokens.is_empty()
        && let Some(found) = matching.iter().find(|asset| {
            let lower = asset.name.to_ascii_lowercase();
            tokens.iter().any(|token| lower.contains(token))
        })
    {
        return Some((*found).clone());
    }
    Some(matching[0].clone())
}

pub fn parse_latest_release(
    value: &Value,
    format: PackageFormat,
    arch: &str,
) -> Result<ReleaseInfo, String> {
    if value["draft"].as_bool() == Some(true) {
        return Err("最新 GitHub Release 仍为草稿状态。".into());
    }
    let tag = value["tag_name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "发布信息中缺少版本号标签。".to_owned())?
        .to_owned();
    let version = Version::parse(&tag).ok_or_else(|| format!("无法解析版本号：{tag}"))?;

    let title = value["name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&tag)
        .to_owned();
    let notes = value["body"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("此版本未附带更新说明。")
        .to_owned();
    let html_url = value["html_url"]
        .as_str()
        .map(str::trim)
        .filter(|url| allowed_github_url(url))
        .unwrap_or(RELEASES_PAGE_URL)
        .to_owned();
    let published_date = value["published_at"]
        .as_str()
        .and_then(|s| s.get(..10))
        .filter(|s| s.len() == 10 && s.bytes().all(|b| b.is_ascii_digit() || b == b'-'))
        .map(str::to_owned);

    let mut parsed_assets = Vec::new();
    let mut checksums_asset = None;
    if let Some(items) = value["assets"].as_array() {
        for item in items {
            let Some(name) = item["name"].as_str().map(str::trim) else {
                continue;
            };
            let Some(download_url) = item["browser_download_url"].as_str().map(str::trim) else {
                continue;
            };
            if !safe_asset_filename(name) || !allowed_github_url(download_url) {
                continue;
            }
            let asset = ReleaseAsset {
                name: name.to_owned(),
                download_url: download_url.to_owned(),
                size: item["size"].as_u64().unwrap_or(0),
            };
            if name == "SHA256SUMS.txt" {
                checksums_asset = Some(asset);
            } else {
                parsed_assets.push(asset);
            }
        }
    }

    let package_asset = select_package_asset(&parsed_assets, format, arch);
    Ok(ReleaseInfo {
        version,
        tag,
        title,
        notes,
        html_url,
        published_date,
        package_asset,
        checksums_asset,
        package_format: format,
    })
}

pub fn parse_sha256sums(content: &str, filename: &str) -> Option<String> {
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.splitn(2, char::is_whitespace);
        let hash = parts.next()?.trim();
        let rest = parts.next()?.trim();
        let candidate = rest.strip_prefix('*').unwrap_or(rest).trim();
        let candidate = candidate.strip_prefix("./").unwrap_or(candidate);
        if candidate == filename
            && hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    if bytes as f64 >= MB {
        format!("{:.1} MB", bytes as f64 / MB)
    } else if bytes as f64 >= KB {
        format!("{:.0} KB", bytes as f64 / KB)
    } else {
        format!("{bytes} B")
    }
}

pub fn format_release_notes_markup(markdown: &str) -> String {
    let mut lines = Vec::new();
    let mut prev_blank = true;

    for raw in markdown.lines() {
        let trimmed_end = raw.trim_end();
        let trimmed = trimmed_end.trim_start();
        if trimmed.is_empty() {
            if !prev_blank {
                lines.push(String::new());
                prev_blank = true;
            }
            continue;
        }
        prev_blank = false;

        let indent_spaces = trimmed_end.len() - trimmed.len();
        if let Some(heading) = strip_markdown_heading(trimmed) {
            let formatted = format_inline_markup(heading);
            lines.push(format!("<b>{formatted}</b>"));
        } else if let Some(item) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            let prefix = if indent_spaces >= 2 { "  • " } else { "• " };
            let formatted = format_inline_markup(item.trim_start());
            lines.push(format!("{prefix}{formatted}"));
        } else {
            lines.push(format_inline_markup(trimmed));
        }
    }

    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    if lines.is_empty() {
        "此版本未附带更新说明。".to_owned()
    } else {
        lines.join("\n")
    }
}

fn strip_markdown_heading(line: &str) -> Option<&str> {
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&hashes) {
        let rest = &line[hashes..];
        rest.strip_prefix(' ').map(str::trim)
    } else {
        None
    }
}

fn format_inline_markup(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;

    while !rest.is_empty() {
        let next_special = rest
            .char_indices()
            .find(|(_, ch)| matches!(ch, '*' | '`' | '['))
            .map(|(idx, _)| idx);

        let Some(pos) = next_special else {
            push_escaped_xml(&mut out, rest);
            break;
        };

        if pos > 0 {
            push_escaped_xml(&mut out, &rest[..pos]);
            rest = &rest[pos..];
        }

        if let Some(after_bold) = rest.strip_prefix("**")
            && let Some(end) = after_bold.find("**")
            && end > 0
        {
            out.push_str("<b>");
            push_escaped_xml(&mut out, &after_bold[..end]);
            out.push_str("</b>");
            rest = &after_bold[end + 2..];
            continue;
        }

        if let Some(after_code) = rest.strip_prefix('`')
            && let Some(end) = after_code.find('`')
            && end > 0
        {
            out.push_str("<tt>");
            push_escaped_xml(&mut out, &after_code[..end]);
            out.push_str("</tt>");
            rest = &after_code[end + 1..];
            continue;
        }

        if let Some(after_bracket) = rest.strip_prefix('[')
            && let Some(close_bracket) = after_bracket.find("](")
            && let Some(close_paren) = after_bracket[close_bracket + 2..].find(')')
        {
            let label = &after_bracket[..close_bracket];
            let url = &after_bracket[close_bracket + 2..close_bracket + 2 + close_paren];
            if !label.is_empty() && (url.starts_with("https://") || url.starts_with("http://")) {
                push_escaped_xml(&mut out, label);
                rest = &after_bracket[close_bracket + 2 + close_paren + 1..];
                continue;
            }
        }

        let mut chars = rest.chars();
        if let Some(ch) = chars.next() {
            let mut buf = [0_u8; 4];
            push_escaped_xml(&mut out, ch.encode_utf8(&mut buf));
            rest = chars.as_str();
        }
    }

    out
}

fn push_escaped_xml(out: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
}

fn http_client() -> Result<&'static reqwest::Client, String> {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    if let Some(client) = CLIENT.get() {
        return Ok(client);
    }
    let client = build_http_client()?;
    Ok(CLIENT.get_or_init(|| client))
}

fn build_http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(format!("EchoPlayer/{CURRENT_VERSION}"))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 5 {
                attempt.stop()
            } else if allowed_github_url(attempt.url().as_str()) {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .connect_timeout(Duration::from_secs(8))
        .read_timeout(Duration::from_secs(30))
        .build()
        .map_err(|_| "无法初始化更新网络客户端。".to_owned())
}

pub async fn check_for_update() -> Result<CheckOutcome, String> {
    let current_version = Version::parse(CURRENT_VERSION)
        .ok_or_else(|| format!("当前应用版本号无效：{CURRENT_VERSION}"))?;
    let client = http_client()?;
    let response = client
        .get(LATEST_RELEASE_API_URL)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .map_err(|_| "连接 GitHub 失败，请检查网络或代理设置后重试。".to_owned())?;

    let status = response.status();
    if status == StatusCode::NOT_FOUND {
        return Ok(CheckOutcome::UpToDate {
            current: CURRENT_VERSION.to_owned(),
            latest_tag: None,
        });
    }
    if status == StatusCode::FORBIDDEN || status == StatusCode::TOO_MANY_REQUESTS {
        return Err("GitHub API 请求频率受限，请稍后再试或直接访问发布页。".into());
    }
    if !status.is_success() {
        return Err(format!("检查更新失败（HTTP {}）。", status.as_u16()));
    }

    let body: Value = response
        .json()
        .await
        .map_err(|_| "GitHub Release 响应格式无效。".to_owned())?;
    let format = PackageFormat::detect();
    let release = parse_latest_release(&body, format, std::env::consts::ARCH)?;
    if release.version > current_version {
        Ok(CheckOutcome::Available(release))
    } else {
        Ok(CheckOutcome::UpToDate {
            current: CURRENT_VERSION.to_owned(),
            latest_tag: Some(release.tag),
        })
    }
}

fn updates_cache_dir() -> Result<PathBuf, String> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
        .ok_or_else(|| "无法定位本地缓存目录。".to_owned())?;
    Ok(base.join("echoplayer").join("updates"))
}

struct PartFileGuard {
    path: Option<PathBuf>,
}

impl PartFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }

    fn disarm(&mut self) {
        self.path = None;
    }
}

impl Drop for PartFileGuard {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            let _ = fs::remove_file(path);
        }
    }
}

pub async fn download_package(
    release: &ReleaseInfo,
    progress_tx: UnboundedSender<DownloadProgress>,
) -> Result<DownloadedPackage, String> {
    let asset = release
        .package_asset
        .as_ref()
        .ok_or_else(|| "当前发行版未提供适用于本系统的安装包。".to_owned())?;
    if !safe_asset_filename(&asset.name) || !allowed_github_url(&asset.download_url) {
        return Err("安装包下载地址无效。".into());
    }

    let cache_dir = updates_cache_dir()?;
    fs::create_dir_all(&cache_dir).map_err(|_| "无法创建更新缓存目录。".to_owned())?;
    let final_path = cache_dir.join(&asset.name);
    let part_path = cache_dir.join(format!("{}.part", asset.name));
    let mut part_guard = PartFileGuard::new(part_path.clone());

    let client = http_client()?;
    let mut response = client
        .get(&asset.download_url)
        .send()
        .await
        .map_err(|_| "下载安装包失败，请检查网络连接。".to_owned())?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("下载安装包失败（HTTP {}）。", status.as_u16()));
    }

    let total = response
        .content_length()
        .filter(|&len| len > 0)
        .or((asset.size > 0).then_some(asset.size));
    if let Some(expected) = total
        && expected > MAX_PACKAGE_BYTES
    {
        return Err("安装包体积超出安全限制，请前往发布页手动下载。".into());
    }

    let mut file =
        fs::File::create(&part_path).map_err(|_| "无法创建本地安装包临时文件。".to_owned())?;
    let mut hasher = Sha256::new();
    let mut downloaded = 0_u64;
    let mut last_notify = Instant::now() - Duration::from_millis(200);

    let _ = progress_tx.send(DownloadProgress {
        downloaded: 0,
        total,
        stage: DownloadStage::Downloading,
    });

    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "下载安装包过程中连接中断。".to_owned())?
    {
        downloaded = downloaded
            .checked_add(chunk.len() as u64)
            .ok_or_else(|| "安装包大小异常。".to_owned())?;
        if downloaded > MAX_PACKAGE_BYTES {
            return Err("安装包体积超出安全限制，已中止下载。".into());
        }
        file.write_all(&chunk)
            .map_err(|_| "写入本地安装包失败，请检查磁盘空间。".to_owned())?;
        hasher.update(&chunk);

        if last_notify.elapsed() >= Duration::from_millis(80) {
            last_notify = Instant::now();
            let _ = progress_tx.send(DownloadProgress {
                downloaded,
                total,
                stage: DownloadStage::Downloading,
            });
        }
    }

    file.flush()
        .map_err(|_| "写入本地安装包失败，请检查磁盘空间。".to_owned())?;
    drop(file);

    let _ = progress_tx.send(DownloadProgress {
        downloaded,
        total,
        stage: DownloadStage::Downloading,
    });

    let actual_sha256 = hasher.finalize_hex();
    let verified_sha256 = if let Some(checksums) = release.checksums_asset.as_ref() {
        let _ = progress_tx.send(DownloadProgress {
            downloaded,
            total,
            stage: DownloadStage::Verifying,
        });
        let expected = fetch_expected_sha256(&client, checksums, &asset.name).await?;
        if actual_sha256 != expected {
            return Err("安装包 SHA-256 校验未通过，文件可能已损坏，请重试。".into());
        }
        true
    } else {
        false
    };

    fs::rename(&part_path, &final_path).map_err(|_| "保存安装包失败，请重试。".to_owned())?;
    part_guard.disarm();

    Ok(DownloadedPackage {
        install_command: release.package_format.install_command(&final_path),
        path: final_path,
        verified_sha256,
    })
}

async fn fetch_expected_sha256(
    client: &reqwest::Client,
    checksums_asset: &ReleaseAsset,
    filename: &str,
) -> Result<String, String> {
    if !allowed_github_url(&checksums_asset.download_url) {
        return Err("校验文件下载地址无效。".into());
    }
    let mut response = client
        .get(&checksums_asset.download_url)
        .send()
        .await
        .map_err(|_| "无法下载 SHA256SUMS.txt 进行校验。".to_owned())?;
    if !response.status().is_success() {
        return Err(format!(
            "下载校验文件失败（HTTP {}）。",
            response.status().as_u16()
        ));
    }
    let mut buf = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "读取校验文件失败。".to_owned())?
    {
        if buf.len() + chunk.len() > MAX_CHECKSUMS_BYTES {
            return Err("校验文件体积异常。".into());
        }
        buf.extend_from_slice(&chunk);
    }
    let text = String::from_utf8(buf).map_err(|_| "校验文件格式无效。".to_owned())?;
    parse_sha256sums(&text, filename)
        .ok_or_else(|| format!("SHA256SUMS.txt 中未找到 {filename} 的校验摘要。"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_and_orders_versions() {
        assert_eq!(
            Version::parse("v0.2.0"),
            Some(Version {
                major: 0,
                minor: 2,
                patch: 0,
                pre: None,
            })
        );
        assert!(Version::parse("v0.2.0").unwrap() > Version::parse("0.1.9").unwrap());
        assert!(Version::parse("v1.0.0").unwrap() > Version::parse("v1.0.0-rc.1").unwrap());
        assert!(Version::parse("v1.0.0-rc.2").unwrap() > Version::parse("v1.0.0-rc.1").unwrap());
        assert!(Version::parse("v1.0.0-beta").unwrap() > Version::parse("v1.0.0-1").unwrap());
        assert_eq!(
            Version::parse("v0.1.0+build.5").unwrap(),
            Version::parse("0.1.0").unwrap()
        );
        assert!(Version::parse("invalid").is_none());
    }

    #[test]
    fn detects_os_release_package_format_and_builds_install_command() {
        let fedora = "NAME=\"Fedora Linux\"\nID=fedora\nVERSION_ID=44\n";
        assert_eq!(
            PackageFormat::detect_from_os_release(fedora),
            PackageFormat::Rpm
        );

        let ubuntu = "ID=ubuntu\nID_LIKE=debian\n";
        assert_eq!(
            PackageFormat::detect_from_os_release(ubuntu),
            PackageFormat::Deb
        );

        let arch = "ID=arch\n";
        assert_eq!(
            PackageFormat::detect_from_os_release(arch),
            PackageFormat::Unknown
        );

        let path = Path::new("/tmp/echo'player/EchoPlayer.rpm");
        assert_eq!(
            PackageFormat::Rpm.install_command(path).as_deref(),
            Some("sudo dnf install '/tmp/echo'\\''player/EchoPlayer.rpm'")
        );
        assert_eq!(
            PackageFormat::Deb
                .install_command(Path::new("/tmp/echoplayer.deb"))
                .as_deref(),
            Some("sudo apt install '/tmp/echoplayer.deb'")
        );
        assert_eq!(PackageFormat::Unknown.install_command(path), None);
    }

    #[test]
    fn validates_github_urls_and_asset_filenames() {
        assert!(allowed_github_url(
            "https://api.github.com/repos/qiyuezzz/EchoPlayer/releases/latest"
        ));
        assert!(allowed_github_url(
            "https://objects.githubusercontent.com/github-production-release-asset/123"
        ));
        assert!(!allowed_github_url("http://github.com/qiyuezzz/EchoPlayer"));
        assert!(!allowed_github_url("https://evil.example/EchoPlayer.rpm"));
        assert!(!allowed_github_url("https://user:pass@github.com/a"));

        assert!(safe_asset_filename("echoplayer-0.2.0-1.x86_64.rpm"));
        assert!(safe_asset_filename("SHA256SUMS.txt"));
        assert!(!safe_asset_filename(""));
        assert!(!safe_asset_filename("../evil.rpm"));
        assert!(!safe_asset_filename("dir/pkg.deb"));
    }

    #[test]
    fn parses_release_json_and_selects_matching_asset() {
        let payload = json!({
            "tag_name": "v0.2.0",
            "name": "EchoPlayer v0.2.0",
            "body": "## 更新日志\n- 新增更新检查",
            "html_url": "https://github.com/qiyuezzz/EchoPlayer/releases/tag/v0.2.0",
            "published_at": "2026-12-13T08:00:00Z",
            "draft": false,
            "assets": [
                {
                    "name": "echoplayer_0.2.0-1_amd64.deb",
                    "browser_download_url": "https://github.com/qiyuezzz/EchoPlayer/releases/download/v0.2.0/echoplayer_0.2.0-1_amd64.deb",
                    "size": 5242880
                },
                {
                    "name": "echoplayer-0.2.0-1.fc44.x86_64.rpm",
                    "browser_download_url": "https://github.com/qiyuezzz/EchoPlayer/releases/download/v0.2.0/echoplayer-0.2.0-1.fc44.x86_64.rpm",
                    "size": 5500000
                },
                {
                    "name": "SHA256SUMS.txt",
                    "browser_download_url": "https://github.com/qiyuezzz/EchoPlayer/releases/download/v0.2.0/SHA256SUMS.txt",
                    "size": 256
                }
            ]
        });

        let rpm_release = parse_latest_release(&payload, PackageFormat::Rpm, "x86_64").unwrap();
        assert_eq!(rpm_release.tag, "v0.2.0");
        assert_eq!(rpm_release.published_date.as_deref(), Some("2026-12-13"));
        assert_eq!(
            rpm_release.package_asset.as_ref().map(|a| a.name.as_str()),
            Some("echoplayer-0.2.0-1.fc44.x86_64.rpm")
        );
        assert_eq!(
            rpm_release
                .checksums_asset
                .as_ref()
                .map(|a| a.name.as_str()),
            Some("SHA256SUMS.txt")
        );

        let deb_release = parse_latest_release(&payload, PackageFormat::Deb, "x86_64").unwrap();
        assert_eq!(
            deb_release.package_asset.as_ref().map(|a| a.name.as_str()),
            Some("echoplayer_0.2.0-1_amd64.deb")
        );
    }

    #[test]
    fn parses_sha256sums_and_formats_sizes() {
        let sums = "\
            0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  echoplayer_0.2.0-1_amd64.deb\n\
            ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789 *./echoplayer-0.2.0-1.fc44.x86_64.rpm\n";
        assert_eq!(
            parse_sha256sums(sums, "echoplayer-0.2.0-1.fc44.x86_64.rpm").as_deref(),
            Some("abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789")
        );
        assert_eq!(parse_sha256sums(sums, "missing.rpm"), None);

        assert_eq!(format_bytes(500), "500 B");
        assert_eq!(format_bytes(2048), "2 KB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MB");
    }

    #[test]
    fn formats_release_notes_markdown_into_escaped_pango_markup() {
        let md = "\n## 新增功能\n- 支持 **记住窗口大小** 与 `Ctrl+,` 快捷键\n  * 详情见 [发布说明](https://github.com/qiyuezzz/EchoPlayer/releases)\n\n\n修复 <tag> & \"quote\" 与 **未闭合 `代码\n";
        let expected = concat!(
            "<b>新增功能</b>\n",
            "• 支持 <b>记住窗口大小</b> 与 <tt>Ctrl+,</tt> 快捷键\n",
            "  • 详情见 发布说明\n",
            "\n",
            "修复 &lt;tag&gt; &amp; &quot;quote&quot; 与 **未闭合 `代码"
        );
        assert_eq!(format_release_notes_markup(md), expected);
        assert_eq!(
            format_release_notes_markup("   \n\n  "),
            "此版本未附带更新说明。"
        );
    }
}
