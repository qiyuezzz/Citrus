# Citrus

[简体中文](README.md) | **English**

An unofficial third-party native Linux desktop player for QQ Music built with Rust, GTK4, libadwaita, and WebKitGTK. Features QQ quick/QR login, music library and playlist management, synced lyrics, MPRIS desktop controls, and blurred album-art gradient backgrounds.

> Note: This project is primarily built via Vibe Coding using large language models.

## Screenshots

| Favorites | Charts |
| --- | --- |
| ![Favorites](data/screenshots/main-compact-sidebar.png) | ![Charts](data/screenshots/charts.png) |
| Hide the sidebar for a wider two-column track list and synced lyrics view. | Browse popular and regional charts in a clean card grid. |

| Lyrics View | Official QQ Quick Login |
| --- | --- |
| ![Lyrics view](data/screenshots/lyrics.png) | ![Official QQ quick login](data/screenshots/login.png) |
| Full-window blurred album-art background with centered, highlighted synced lyrics. | Built-in official authorization window supporting one-click local QQ login or QR scan. |

## Local music and playback recovery

- Add music folders using the folder button in the local library. The app watches subdirectories while running and batches file updates by directory. Folder changes trigger a tree scan. You can rescan manually if monitoring is unavailable.
- Use the track menu or player controls to favorite local music or add it to a playlist without a QQ account. Open local favorites or playlists from the view menu. Create, rename and delete playlists or edit their tracks without changing audio files.
- Import UTF-8 M3U or M3U8 playlists with absolute paths, paths relative to the playlist, or local file URIs. Import preserves the first occurrence of each supported file and skips network URLs and missing files. Favorites and playlists store paths, so moved tracks need to be added again. Files outside the library folders are not monitored.
- A normal exit saves the queue, current track, position and volume. Playback starts paused and resumes on Play for seekable sources. Online queues saved while signed in require the same account. The app stores `playback.json` and `collections.json` under `$XDG_DATA_HOME/citrus/`, normally `~/.local/share/citrus/`.

## Getting Started

Requires Rust 1.92+, development packages for GTK 4.14+, libadwaita 1.5+, and WebKitGTK 6.0 (`webkitgtk-6.0`), along with GTK's GStreamer media backend, corresponding audio codec plugins, and a system keyring / Secret Service (such as GNOME Keyring; automatically uses the Secret Portal inside Flatpak). `pkg-config` is required to build. Targets Linux.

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
| Local Library | `local/library.rs` coordinates scans, `scan.rs` walks directories, `cache.rs` handles versioned metadata, `model.rs` defines tracks, and `group.rs` and `query.rs` handle grouping, filtering and sorting |
| Local Pages | `ui/local.rs` loads pages, `ui/local/state.rs` manages folders, sorting and filters, `model.rs` provides rows on demand, and `folders.rs` manages the folder dialog |
| Favorites | `catalog/library.rs` reads online favorites. `ui/liked.rs` manages session-specific snapshots, sorting, cancellation and favorite edits |
| Login & API | `login/` handles the authorization window and QR interactions; `api/` handles sessions, transport, favorites, playlists, and media URLs |
| Player | `player/playback.rs` orchestrates playback; `order.rs` determines track ordering; `media.rs` manages media lifecycle and seeking |
| Audio Streaming | `stream/imp.rs` bridges to GIO; `buffer.rs` manages chunked caching; `worker.rs` handles HTTP prefetching and retries |
| Lyrics & Theme | `lyrics.rs` parses lyrics; `player/lyrics.rs` syncs progress; `player/lyrics_view.rs` renders lyrics; `theme/blur.rs` processes cover pixels |
| Desktop Controls | `player/desktop.rs` connects the player to MPRIS; `mpris.rs` registers the D-Bus service; `mpris/` handles metadata and cover caching |
| Update Checker | `update.rs` displays update dialogs and banners; `update/release.rs` parses GitHub Releases and streams package downloads; `update/sha256.rs` verifies checksums |

When adding an online page, start from `catalog::Page` and `catalog::load`, implement a loader for the data source returning `Content`. Different endpoints use page numbers or offsets; the loader computes `Content.next` and the UI passes it back directly. Playback order rules can be unit-tested independently in `player/order.rs`.

Local pages request an index through `LocalLibrary::start`. Browsing reuses the current scan. A manual refresh or folder change starts a new scan. Only the latest scan can replace the disk cache and deliver results. Leaving a local page clears its model and pending filter requests. Going back restores the query, sort order and scroll position from history.

### Local Checks

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

Audio stream tests spin up a temporary HTTP server on loopback and require permission to bind a local port. In an environment with a GTK display, you can also run `cargo test --locked virtual_grid_recycles_rows -- --ignored` to test grid recycling, insertion/removal, and scrolling with 2,000 simulated tracks.

Track and card grids recycle widgets through GTK GridView. Row and card thumbnails are limited to 96 and 384 pixels on the long edge. The player loads larger artwork separately. The thumbnail LRU holds up to 200 textures with an estimated 48 MiB budget at four bytes per pixel. This excludes textures retained by widgets, player artwork and temporary decoding buffers. Disk caches under `$XDG_CACHE_HOME/citrus` (default `~/.cache/citrus`) retain up to 256 thumbnails and 24 MPRIS images for seven days.

### Performance benchmarks

```sh
cargo test --locked --release perf_ -- --ignored --nocapture --test-threads=1
cargo test --locked --release virtual_card_grid_recycles_and_appends -- --ignored --nocapture
```

The first command generates 10,000 and 50,000 tracks and compares cloning, filtering and sorting with indexed queries using a cached order. It checks that results and ordering match. Index construction, first and cached sorts, and 2400×2400 JPEG decoding are timed separately. Results are medians of nine samples. Queries exclude GTK rendering. The image benchmark uses a solid-color sample and measures full-size decoding, thumbnail generation, PNG encoding and cached PNG decoding separately, excluding disk I/O. Some system image codecs require D-Bus.

The second command requires a GTK display. It reports a single model and grid mount time for 5,000 cards before painting, counts instantiated children, and checks activation after appending and scrolling. Compare results on the same machine.

## Packaging & Release

### Local Packaging

Build an `.rpm` on Fedora / RHEL-based distributions (requires `rpm-build`, `desktop-file-utils`, and the development packages listed above):

```sh
./packaging/build-rpm.sh
# Output in target/rpm/citrus-*.rpm
sudo dnf install ./target/rpm/citrus-*.rpm
```

Build a `.deb` on Debian / Ubuntu-based distributions (requires `cargo-deb` and the development packages listed above):

```sh
cargo deb --locked
# Output in target/debian/citrus_*.deb
sudo apt install ./target/debian/citrus_*.deb
```

Build a Flatpak package (requires `flatpak-builder`, `org.gnome.Platform//51`, `org.gnome.Sdk//51`, `org.freedesktop.Sdk.Extension.rust-stable`, and Python 3):

```sh
# 1. Generate offline dependencies into packaging/flatpak/cargo-sources.json
python3 packaging/flatpak/generate-cargo-sources.py Cargo.lock -o packaging/flatpak/cargo-sources.json

# 2. Build locally and install to user installation
flatpak-builder --force-clean --user --install-deps-from=flathub --install --repo=build-repo build-dir packaging/flatpak/io.github.qiyuezzz.Citrus.yml

# 3. Validate manifest and exported repository
flatpak run --command=flatpak-builder-lint org.flatpak.Builder manifest packaging/flatpak/io.github.qiyuezzz.Citrus.yml
flatpak run --command=flatpak-builder-lint org.flatpak.Builder repo build-repo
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
