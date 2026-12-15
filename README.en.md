# EchoPlayer

[简体中文](README.md) | **English**

An unofficial third-party native Linux desktop player for QQ Music built with Rust, GTK4, libadwaita, and WebKitGTK. Features QQ quick/QR login, music library and playlist management, synced lyrics, MPRIS desktop controls, and blurred album-art gradient backgrounds.

> Note: This project is primarily built via Vibe Coding using large language models.

## Screenshots

![Main window with navigation sidebar](data/screenshots/main-sidebar.png)

| Collapsed Sidebar | Charts |
| --- | --- |
| ![Collapsed sidebar](data/screenshots/main-compact-sidebar.png) | ![Charts](data/screenshots/charts.png) |
| Hide the sidebar for a wider two-column track list and synced lyrics view. | Browse popular and regional charts in a clean card grid. |

| Lyrics View | Official QQ Quick Login |
| --- | --- |
| ![Lyrics view](data/screenshots/lyrics.png) | ![Official QQ quick login](data/screenshots/login.png) |
| Full-window blurred album-art background with centered, highlighted synced lyrics. | Built-in official authorization window supporting one-click local QQ login or QR scan. |

## Getting Started

Requires Rust 1.92+, development packages for GTK 4.14+, libadwaita 1.5+, and WebKitGTK 6.0 (`webkitgtk-6.0`), along with GTK's GStreamer media backend, corresponding audio codec plugins, and a system Secret Service (such as GNOME Keyring). `pkg-config` is required to build. Targets Linux.

```sh
cargo run --locked
```

## Developer Guide

The application starts from `src/main.rs`. Entry points and shared state for each feature live in `src/<module>.rs`, with implementation details organized in the directory of the same name.

| Feature | Code Location |
| --- | --- |
| Window & Pages | `ui/window.rs` assembles the window; `actions.rs` binds actions; `navigation.rs` switches pages; `lists.rs` renders lists; `playlists.rs` manages the sidebar and playlist operations; `playlists/` handles management dialogs and adding tracks |
| Pagination & Queue | `ui/pagination.rs` appends pages; `ui/queue_feed.rs` manages background prefetching, retry cursors, and continuous playback |
| Search & Catalog | `catalog.rs` defines pages and data models, dispatching to search, discovery, recommendation, and library modules under `catalog/` |
| Login & API | `login/` handles the authorization window and QR interactions; `api/` handles sessions, transport, favorites, playlists, and media URLs |
| Player | `player/playback.rs` orchestrates playback; `order.rs` determines track ordering; `media.rs` manages media lifecycle and seeking |
| Audio Streaming | `stream/imp.rs` bridges to GIO; `buffer.rs` manages chunked caching; `worker.rs` handles HTTP prefetching and retries |
| Lyrics & Theme | `lyrics.rs` parses lyrics; `player/lyrics.rs` syncs progress; `player/lyrics_view.rs` renders lyrics; `theme/blur.rs` processes cover pixels |
| Desktop Controls | `player/desktop.rs` connects the player to MPRIS; `mpris.rs` registers the D-Bus service; `mpris/` handles metadata and cover caching |
| Update Checker | `update.rs` displays update dialogs and banners; `update/release.rs` parses GitHub Releases and streams package downloads; `update/sha256.rs` verifies checksums |

When adding a new page, start from `catalog::Page` and `catalog::load`, implement a loader for the data source returning `Content`. Different endpoints use page numbers or offsets; the loader computes `Content.next` and the UI passes it back directly. Playback order rules can be unit-tested independently in `player/order.rs`.

### Local Checks

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

Audio stream tests spin up a temporary HTTP server on loopback and require permission to bind a local port. In an environment with a GTK display, you can also run `cargo test --locked virtual_grid_recycles_rows -- --ignored` to test grid recycling, insertion/removal, and scrolling with 2,000 simulated tracks.

The track list uses GTK `GridView` with 150×150 thumbnails, while the player uses 300×300 cover art. Lists and cards cache up to 200 textures in memory. Disk cache lives under `$XDG_CACHE_HOME/echoplayer` (default `~/.cache/echoplayer`), retaining up to 256 images in `thumbnails` and 24 in `mpris`. Images older than 7 days are re-downloaded on the next disk read.

## Packaging & Release

### Local Packaging

Build an `.rpm` on Fedora / RHEL-based distributions (requires `rpm-build`, `desktop-file-utils`, and the development packages listed above):

```sh
./packaging/build-rpm.sh
# Output in target/rpm/echoplayer-*.rpm
sudo dnf install ./target/rpm/echoplayer-*.rpm
```

Build a `.deb` on Debian / Ubuntu-based distributions (requires `cargo-deb` and the development packages listed above):

```sh
cargo deb --locked
# Output in target/debian/echoplayer_*.deb
sudo apt install ./target/debian/echoplayer_*.deb
```

### Automated GitHub Releases

The repository includes `.github/workflows/release.yml`:

1. Update `version` in `Cargo.toml` and commit;
2. Create and push a matching version tag (e.g., `git tag v0.1.0 && git push origin v0.1.0`);
3. GitHub Actions automatically builds x86_64 and ARM64 `.deb` and `.rpm` packages using `ubuntu-24.04`, `ubuntu-24.04-arm`, and `fedora:44` containers, generates `SHA256SUMS.txt`, and publishes them to GitHub Releases.

You can also trigger `workflow_dispatch` manually on the GitHub Actions page for test builds (artifacts are saved to the workflow run without creating a Release).

## Acknowledgements

- QQ Music API support is powered by [YAQMC/qm-api-rs](https://github.com/YAQMC/qm-api-rs) (`GPL-3.0-or-later`).
- UI styling and dynamic blurred album-art background design are inspired by [Amberol](https://gitlab.gnome.org/World/amberol).

## License

Licensed under the [GNU General Public License v3.0 or later](LICENSE) (`GPL-3.0-or-later`). This is an unofficial third-party client and is not affiliated with Tencent or QQ Music.
