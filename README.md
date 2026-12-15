# EchoPlayer

**简体中文** | [English](README.en.md)

用 Rust、GTK4、libadwaita 与 WebKitGTK 编写的第三方 Linux 原生 QQ 音乐桌面播放器。支持 QQ 快捷/扫码登录、乐库与歌单管理、实时同步歌词、MPRIS 桌面控制及专辑封面模糊渐变背景。

> 注：本项目主要通过 Vibe Coding 方式由大语言模型产出。

## 界面预览

![主界面与导航侧栏](data/screenshots/main-sidebar.png)

| 收起侧栏 | 排行榜 |
| --- | --- |
| ![收起侧栏](data/screenshots/main-compact-sidebar.png) | ![排行榜](data/screenshots/charts.png) |
| 隐藏侧栏，专注浏览歌曲列表与同步歌词。 | 卡片网格浏览热门与地区榜单。 |

| 歌词视图 | QQ 官方快捷登录 |
| --- | --- |
| ![歌词视图](data/screenshots/lyrics.png) | ![QQ 官方快捷登录](data/screenshots/login.png) |
| 沉浸式封面模糊背景与居中滚动歌词。 | 支持本机 QQ 一键授权及扫码登录。 |

## 启动

需要 Rust 1.92+、GTK 4.14+、libadwaita 1.5+、WebKitGTK 6.0（`webkitgtk-6.0`）的开发包，以及 GTK 的 GStreamer 媒体后端和对应音频解码插件与系统 Secret Service（如 GNOME Keyring）。构建需要 `pkg-config`。以 Linux 为目标开发。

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
| 登录与请求 | `login/` 处理授权窗口和二维码交互，`api/` 处理会话、请求传输、收藏、歌单和媒体地址 |
| 播放器 | `player/playback.rs` 编排播放流程，`order.rs` 决定曲目顺序，`media.rs` 管理媒体生命周期和跳转 |
| 音频流 | `stream/imp.rs` 对接 GIO，`buffer.rs` 管理分块缓存，`worker.rs` 处理 HTTP 预取和重试 |
| 歌词与背景 | `lyrics.rs` 解析歌词，`player/lyrics.rs` 同步进度，`player/lyrics_view.rs` 渲染歌词，`theme/blur.rs` 处理封面像素 |
| 桌面控制 | `player/desktop.rs` 连接播放器与 MPRIS，`mpris.rs` 注册 D-Bus 服务，`mpris/` 处理元数据与封面缓存 |
| 更新检查 | `update.rs` 展示更新对话框与横幅通知，`update/release.rs` 解析 GitHub Releases 并流式下载安装包，`update/sha256.rs` 校验摘要 |

新增页面时，从 `catalog::Page` 和 `catalog::load` 开始，按数据来源实现加载函数并返回 `Content`。不同接口分别使用页码或偏移量，加载函数负责计算 `Content.next`，界面直接回传该值。修改播放模式时，可在 `player/order.rs` 中单独测试切歌规则。

### 本地检查

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

音频流测试会在本机回环地址启动临时 HTTP 服务，需要允许绑定本地端口。有 GTK 图形环境时，可运行 `cargo test --locked virtual_grid_recycles_rows -- --ignored`，用 2,000 首模拟歌曲检查网格复用、增删和滚动。

歌曲列表使用 GTK GridView 和 150×150 缩略图，播放器使用 300×300 封面。列表及卡片在内存中最多缓存 200 张纹理。磁盘缓存在 `$XDG_CACHE_HOME/echoplayer`（默认 `~/.cache/echoplayer`）下，`thumbnails` 和 `mpris` 分别保留最多 256 和 24 张图片。超过 7 天的图片在下次从磁盘读取时重新下载。

## 打包与发布

### 本地打包

在 Fedora / RHEL 系发行版上构建 `.rpm`（需要 `rpm-build`、`desktop-file-utils` 及上述开发包）：

```sh
./packaging/build-rpm.sh
# 产物位于 target/rpm/echoplayer-*.rpm
sudo dnf install ./target/rpm/echoplayer-*.rpm
```

在 Debian / Ubuntu 系发行版上构建 `.deb`（需要 `cargo-deb` 及上述开发包）：

```sh
cargo deb --locked
# 产物位于 target/debian/echoplayer_*.deb
sudo apt install ./target/debian/echoplayer_*.deb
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
