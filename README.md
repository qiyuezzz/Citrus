# Citrus

**简体中文** | [English](README.en.md)

用 Rust、GTK4、libadwaita 与 WebKitGTK 编写的第三方 Linux 原生 QQ 音乐桌面播放器。支持 QQ 快捷/扫码登录、乐库与歌单管理、实时同步歌词、MPRIS 桌面控制及专辑封面模糊渐变背景。

> 注：本项目主要通过 Vibe Coding 方式由大语言模型产出。

## 界面预览

| 收藏列表 | 排行榜 |
| --- | --- |
| ![收藏列表](data/screenshots/main-compact-sidebar.png) | ![排行榜](data/screenshots/charts.png) |
| 隐藏侧栏，专注浏览歌曲列表与同步歌词。 | 卡片网格浏览热门与地区榜单。 |

| 歌词视图 | QQ 官方快捷登录 |
| --- | --- |
| ![歌词视图](data/screenshots/lyrics.png) | ![QQ 官方快捷登录](data/screenshots/login.png) |
| 沉浸式封面模糊背景与居中滚动歌词。 | 支持本机 QQ 一键授权及扫码登录。 |

## 本地音乐与续播

- 通过「本地乐库」标题栏的文件夹按钮添加音乐目录。应用运行时会监听子目录，合并连续变化后增量扫描。目录结构变化会重新遍历目录树，监听不可用时可手动重新扫描。
- 在本地歌曲的更多菜单或播放栏中收藏歌曲、加入歌单。通过视图菜单打开「本地收藏」或「本地歌单」，无需登录 QQ。歌单支持新建、改名、增删歌曲和删除歌单，操作保留原音频文件。
- 在「本地歌单」导入 UTF-8 编码的 M3U 或 M3U8。支持绝对路径、相对于歌单的路径和本地文件 URI，按原顺序保留首次出现的有效音频，跳过网络地址和缺失文件。收藏和歌单按路径记录，移动文件后需重新添加。扫描目录之外的歌曲不受目录监听。
- 正常退出时保存队列、当前歌曲、进度和音量。下次启动保持暂停，点击播放后在可定位的音源上续播。已登录时保存的在线队列仅对同一账号恢复。数据保存在 `$XDG_DATA_HOME/citrus/`，默认位于 `~/.local/share/citrus/`，分别为 `playback.json` 和 `collections.json`。

## 启动

需要 Rust 1.92+、GTK 4.14+、libadwaita 1.5+、WebKitGTK 6.0（`webkitgtk-6.0`）的开发包，以及 GTK 的 GStreamer 媒体后端和对应音频解码插件与系统凭据服务（如 GNOME Keyring；在 Flatpak 沙箱下自动通过 Secret Portal 访问）。构建需要 `pkg-config`。以 Linux 为目标开发。

```sh
cargo run --locked
```

## 开发导航

应用从 `src/main.rs` 启动。各功能的入口和共享状态放在 `src/<模块名>.rs`，具体实现放在同名目录中。

| 功能 | 代码位置 |
| --- | --- |
| 窗口与页面 | `ui/window.rs` 组装窗口，`actions.rs` 绑定操作，`navigation.rs` 切换页面，`lists.rs` 渲染列表，`playlists.rs` 管理侧栏和歌单操作，`playlists/` 处理管理弹窗和添加歌曲 |
| 分页与队列 | `ui/pagination.rs` 追加当前页面，`ui/queue_feed.rs` 管理后台预取、重试游标和播完续播 |
| 搜索与乐库 | `catalog.rs` 定义页面和数据模型，按页面分派到 `catalog/` 下的搜索、发现、推荐和乐库模块 |
| 本地乐库 | `local/library.rs` 调度扫描批次，`scan.rs` 遍历目录，`cache.rs` 读写版本化缓存，`model.rs` 定义曲目，`group.rs` 和 `query.rs` 负责分组、搜索和排序 |
| 本地页面 | `ui/local.rs` 加载和展示页面，`ui/local/state.rs` 管理目录、排序和筛选状态，`model.rs` 按需提供可见行，`folders.rs` 管理目录弹窗 |
| 收藏列表 | `catalog/library.rs` 读取在线收藏，`ui/liked.rs` 按账号会话管理完整快照、排序、加载取消和红心同步 |
| 登录与请求 | `login/` 处理授权窗口和二维码交互，`api/` 处理会话、请求传输、收藏、歌单和媒体地址 |
| 播放器 | `player/playback.rs` 编排播放流程，`order.rs` 决定曲目顺序，`media.rs` 管理媒体生命周期和跳转 |
| 音频流 | `stream/imp.rs` 对接 GIO，`buffer.rs` 管理分块缓存，`worker.rs` 处理 HTTP 预取和重试 |
| 歌词与背景 | `lyrics.rs` 解析歌词，`player/lyrics.rs` 同步进度，`player/lyrics_view.rs` 渲染歌词，`theme/blur.rs` 处理封面像素 |
| 桌面控制 | `player/desktop.rs` 连接播放器与 MPRIS，`mpris.rs` 注册 D-Bus 服务，`mpris/` 处理元数据与封面缓存 |
| 更新检查 | `update.rs` 展示更新对话框与横幅通知，`update/release.rs` 解析 GitHub Releases 并流式下载安装包，`update/sha256.rs` 校验摘要 |

新增在线页面时，从 `catalog::Page` 和 `catalog::load` 开始，按数据来源实现加载函数并返回 `Content`。不同接口分别使用页码或偏移量，加载函数负责计算 `Content.next`，界面直接回传该值。修改播放模式时，可在 `player/order.rs` 中单独测试切歌规则。

本地页面通过 `LocalLibrary::start` 获取索引。普通浏览复用当前扫描批次，手动刷新和目录变化创建新批次。只有最新批次能替换磁盘缓存并返回页面结果。离开本地页面会清理当前模型和筛选请求，返回时从历史记录恢复搜索词、排序和滚动位置。

### 本地检查

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

音频流测试会在本机回环地址启动临时 HTTP 服务，需要允许绑定本地端口。有 GTK 图形环境时，可运行 `cargo test --locked virtual_grid_recycles_rows -- --ignored`，用 2,000 首模拟歌曲检查网格复用、增删和滚动。

歌曲和卡片均通过 GTK GridView 复用控件。歌曲行、卡片的缩略图长边分别限制为 96 和 384 像素，播放器单独读取大图。缩略图内存缓存按最近使用顺序淘汰，最多 200 张，按每像素 4 字节估算不超过 48 MiB。该预算不包含当前控件持有的纹理、播放器大图及解码临时内存。磁盘缓存位于 `$XDG_CACHE_HOME/citrus`（默认 `~/.cache/citrus`），`thumbnails` 和 `mpris` 分别保留最多 256 和 24 张图片，有效期 7 天。

### 性能基准

```sh
cargo test --locked --release perf_ -- --ignored --nocapture --test-threads=1
cargo test --locked --release virtual_card_grid_recycles_and_appends -- --ignored --nocapture
```

第一条命令生成 1 万和 5 万首模拟曲目，对比复制、筛选、排序与使用缓存排序的索引查询，校验结果和顺序一致。索引构建、首次排序、重复排序和 2400×2400 JPEG 解码分别计时，报告 9 次测量的中位数。查询计时不含 GTK 渲染，图片使用纯色合成样本，分别报告原图解码、缩略图生成、PNG 编码和已缓存 PNG 解码耗时，不含磁盘读写。部分系统的图片编解码需要 D-Bus。

第二条命令需要 GTK 图形会话，报告 5,000 张卡片的单次模型和网格挂载时间（不含首帧绘制）及实际子控件数量，并验证分页追加和滚动后的点击目标。建议在同一台设备上比较结果。

## 打包与发布

### 本地打包

在 Fedora / RHEL 系发行版上构建 `.rpm`（需要 `rpm-build`、`desktop-file-utils` 及上述开发包）：

```sh
./packaging/build-rpm.sh
# 产物位于 target/rpm/citrus-*.rpm
sudo dnf install ./target/rpm/citrus-*.rpm
```

在 Debian / Ubuntu 系发行版上构建 `.deb`（需要 `cargo-deb` 及上述开发包）：

```sh
cargo deb --locked
# 产物位于 target/debian/citrus_*.deb
sudo apt install ./target/debian/citrus_*.deb
```

构建 Flatpak 包（需要 `flatpak-builder`、`org.gnome.Platform//51`、`org.gnome.Sdk//51`、`org.freedesktop.Sdk.Extension.rust-stable//26.08` 及 Python 3）：

```sh
# 1. 生成离线依赖清单到 packaging/flatpak/cargo-sources.json
python3 packaging/flatpak/generate-cargo-sources.py Cargo.lock -o packaging/flatpak/cargo-sources.json

# 2. 本地构建并安装到用户目录
flatpak-builder --force-clean --user --install-deps-from=flathub --install --repo=build-repo build-dir packaging/flatpak/io.github.qiyuezzz.Citrus.yml

# 3. 校验清单与构建仓库
flatpak run --command=flatpak-builder-lint org.flatpak.Builder manifest packaging/flatpak/io.github.qiyuezzz.Citrus.yml
flatpak run --command=flatpak-builder-lint org.flatpak.Builder repo build-repo
```

### GitHub 自动发布

仓库配置了 `.github/workflows/release.yml`：

1. 更新 `Cargo.toml` 中的 `version` 并提交；
2. 创建并推送与版本号对应的 tag（例如 `git tag v0.1.0 && git push origin v0.1.0`）；
3. GitHub Actions 会自动在 `ubuntu-24.04`、`ubuntu-24.04-arm` 与 `fedora:44` 容器中分别打包 x86_64 与 ARM64 架构的 `.deb` 和 `.rpm`，生成 `SHA256SUMS.txt` 并发布到 GitHub Releases。

也可以在 GitHub Actions 页面手动触发 `workflow_dispatch` 进行试构建（产物保存在 workflow artifacts，不会发布 Release）。

## 致谢

- QQ 音乐接口能力基于 [YAQMC/qm-api-rs](https://github.com/YAQMC/qm-api-rs)（`GPL-3.0-or-later`）。
- 界面风格与专辑封面动态背景的设计灵感参考了 [Amberol](https://gitlab.gnome.org/World/amberol)。

## 许可证

本项目基于 [GNU General Public License v3.0 or later](LICENSE)（`GPL-3.0-or-later`）开源。本项目为非官方第三方客户端，与腾讯或 QQ 音乐无任何关联。
