//! 本地乐库。扫描与查询在后台执行，界面只接收当前批次的结果。
mod artwork;
mod cache;
pub mod collections;
mod group;
mod library;
mod lyrics;
mod model;
mod query;
mod scan;

#[cfg(test)]
pub(crate) mod tests;
pub use scan::affects_library;

pub use artwork::{EMBEDDED_ART_PREFIX, extract_embedded_cover, read_file_uri_cover};
pub use group::shorten_home_path;
pub use library::{LocalLibrary, ScanMode};
pub use lyrics::load_lyrics;
pub use model::LocalTrack;
pub use query::{Index, LocalPageSnapshot};
