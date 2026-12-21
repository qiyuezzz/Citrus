//! 版本化的曲目缓存。写入先落到同目录临时文件，由扫描调度器决定是否提交。
use super::LocalTrack;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use std::{
    collections::HashMap,
    fs,
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
};

const VERSION: u64 = 2;

#[derive(Serialize, Deserialize)]
struct CacheFile<T> {
    version: u64,
    tracks: T,
}

pub(super) fn path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))?;
    Some(base.join("citrus").join("local-library.json"))
}

pub(super) fn read(path: &Path) -> HashMap<PathBuf, LocalTrack> {
    let Ok(data) = fs::read(path) else {
        return HashMap::new();
    };
    if let Ok(file) = serde_json::from_slice::<CacheFile<Vec<LocalTrack>>>(&data) {
        if file.version != VERSION {
            return HashMap::new();
        }
        return file
            .tracks
            .into_iter()
            .filter_map(normalize_cached_track)
            .collect();
    }
    // 单次解析失败时逐条解析，以便单条损坏时继续复用其他歌曲。
    let Ok(file) = serde_json::from_slice::<CacheFile<Vec<&RawValue>>>(&data) else {
        return HashMap::new();
    };
    if file.version != VERSION {
        return HashMap::new();
    }
    file.tracks
        .into_iter()
        .filter_map(|raw| {
            let track: LocalTrack = serde_json::from_str(raw.get()).ok()?;
            normalize_cached_track(track)
        })
        .collect()
}

fn normalize_cached_track(mut track: LocalTrack) -> Option<(PathBuf, LocalTrack)> {
    if track.path.as_os_str().is_empty() || track.title.is_empty() {
        return None;
    }
    if track.dir_path.as_os_str().is_empty() {
        track.dir_path = track.path.parent()?.to_owned();
    }
    Some((track.path.clone(), track))
}

pub(super) struct Pending {
    temp: PathBuf,
    destination: PathBuf,
}

impl Pending {
    pub(super) fn stage(path: &Path, tracks: &[LocalTrack]) -> io::Result<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let temp =
            path.with_file_name(format!(".local-library-{:016x}.tmp", rand::random::<u64>()));
        let file = fs::File::create_new(&temp)?;
        let pending = Self {
            temp,
            destination: path.to_owned(),
        };
        let mut out = BufWriter::new(file);
        // JSON 路径必须是 UTF-8。个别无法编码的曲目下次重新解析，仍保留在内存乐库中。
        let rows: Vec<_> = tracks
            .iter()
            .filter(|t| {
                t.path.to_str().is_some()
                    && t.dir_path.to_str().is_some()
                    && t.folder_cover.as_ref().is_none_or(|p| p.to_str().is_some())
            })
            .collect();
        serde_json::to_writer(
            &mut out,
            &CacheFile {
                version: VERSION,
                tracks: rows,
            },
        )?;
        out.flush()?;
        out.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        Ok(pending)
    }

    pub(super) fn commit(mut self) -> io::Result<()> {
        fs::rename(&self.temp, &self.destination)?;
        self.temp.clear();
        Ok(())
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        if !self.temp.as_os_str().is_empty() {
            let _ = fs::remove_file(&self.temp);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local::tests::TestDir;

    #[test]
    fn reads_existing_v2_records_independently() {
        let dir = TestDir::new();
        let path = dir.0.join("library.json");
        fs::write(&path, r#"{"version":2,"tracks":[
          {"path":"/music/ok.flac","title":"好歌","size":100,"mtime_secs":7,"mtime_nanos":8,"artist":"歌手","album_artist":"组合"},
          {"path":"/music/bad.mp3","title":"bad","size":"invalid","mtime_secs":1,"mtime_nanos":0},
          {"path":"","title":"missing","size":123,"mtime_secs":2,"mtime_nanos":0}
        ]}"#).unwrap();
        let loaded = read(&path);
        assert_eq!(loaded.len(), 1);
        let t = &loaded[Path::new("/music/ok.flac")];
        assert_eq!(t.dir_path, Path::new("/music"));
        assert_eq!(t.album_artist, "组合");
        assert_eq!(t.mtime_nanos, 8);
        for raw in [r#"{"version":1,"tracks":[]}"#, r#"{"version":2,"tracks":["#] {
            fs::write(&path, raw).unwrap();
            assert!(read(&path).is_empty());
        }
    }

    #[test]
    fn cache_roundtrips_metadata_without_transient_folder_stamp() {
        let dir = TestDir::new();
        let path = dir.0.join("library.json");
        let mut tracks = crate::benchmarks::library(3);
        tracks[0].album_artist = "乐队".into();
        tracks[0].folder_cover = Some("/music/专辑/cover.jpg".into());
        tracks[0].folder_stamp = (10, 2, 50);
        Pending::stage(&path, &tracks).unwrap().commit().unwrap();
        tracks[0].folder_stamp = Default::default();
        let loaded = read(&path);
        assert_eq!(loaded.len(), tracks.len());
        for track in tracks {
            assert_eq!(loaded.get(&track.path), Some(&track));
        }
        let mut data: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(data["version"], 2);
        data["version"] = 99.into();
        fs::write(&path, data.to_string()).unwrap();
        assert!(read(&path).is_empty());
    }

    #[test]
    fn discarded_and_failed_writes_leave_no_temporary_files() {
        let dir = TestDir::new();
        let path = dir.0.join("library.json");
        fs::write(&path, "previous").unwrap();
        let pending = Pending::stage(&path, &[]).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "previous");
        drop(pending);
        assert_eq!(fs::read_to_string(&path).unwrap(), "previous");
        let blocked = dir.0.join("directory");
        fs::create_dir(&blocked).unwrap();
        assert!(Pending::stage(&blocked, &[]).unwrap().commit().is_err());
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 2);
    }
}
