//! 版本比较、发行版识别及安装命令。
use std::{cmp::Ordering, fs, path::Path};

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
                    "fedora"
                    | "rhel"
                    | "centos"
                    | "rocky"
                    | "almalinux"
                    | "opensuse"
                    | "opensuse-tumbleweed"
                    | "opensuse-leap"
                    | "suse"
                    | "ol" => return Self::Rpm,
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
