//! 本地元数据及其到播放器曲目的转换。
use super::artwork;
use crate::catalog::Track;
use gtk::{gio, prelude::FileExt};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalTrack {
    pub path: PathBuf,
    #[serde(default)]
    pub dir_path: PathBuf,
    pub size: u64,
    pub mtime_secs: u64,
    pub mtime_nanos: u32,
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub album_artist: String,
    #[serde(default)]
    pub seconds: u64,
    pub track_number: Option<u32>,
    pub disc_number: Option<u32>,
    #[serde(default)]
    pub has_embedded_cover: bool,
    pub folder_cover: Option<PathBuf>,
    // 每次扫描按目录重新读取，不能沿用音频文件的旧时间戳。
    #[serde(skip)]
    pub folder_stamp: (u64, u32, u64),
}

impl LocalTrack {
    pub fn cover_key(&self) -> String {
        if self.has_embedded_cover {
            artwork::embedded_art_key(&self.path, self.mtime_secs, self.mtime_nanos)
        } else if let Some(cover) = &self.folder_cover {
            let (secs, nanos, size) = self.folder_stamp;
            format!("{}#{secs}-{nanos}-{size}", gio::File::for_path(cover).uri())
        } else {
            String::new()
        }
    }

    pub fn to_track(&self) -> Track {
        let cover = self.cover_key();
        let artist = if self.artist.trim().is_empty() {
            "未知歌手".to_owned()
        } else {
            self.artist.clone()
        };
        Track {
            mid: format!("local_{:016x}", fnv1a64(&self.path.to_string_lossy())),
            id: None,
            song_type: 0,
            title: self.title.clone(),
            artist,
            album: self.album.clone(),
            seconds: self.seconds,
            // 版本仅用于缩略图，播放器和 MPRIS 需要真实的文件 URI。
            cover: if cover.starts_with("file://") {
                cover.split('#').next().unwrap_or_default().to_owned()
            } else {
                cover.clone()
            },
            thumbnail: cover,
            local_path: Some(self.path.clone()),
        }
    }
}

fn fnv1a64(input: &str) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in input.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}
