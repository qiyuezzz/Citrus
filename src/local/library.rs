//! 在调用线程确定扫描批次，后台共享扫描结果。过期任务不能提交缓存或更新界面。
use super::{Index, cache, scan};
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
};
use tokio::{runtime::Handle, task::JoinError};

pub enum ScanMode {
    Reuse,
    Refresh,
    Changed(HashSet<PathBuf>),
}

type Changes = (Arc<Index>, HashSet<PathBuf>);
struct Batch {
    changes: Mutex<Option<Changes>>,
    folders: Vec<String>,
    index: OnceLock<Arc<Index>>,
}

#[derive(Clone)]
pub struct LocalLibrary {
    current: Arc<Mutex<Option<Arc<Batch>>>>,
    cache: Option<PathBuf>,
}

impl Default for LocalLibrary {
    fn default() -> Self {
        Self {
            current: Default::default(),
            cache: if cfg!(test) { None } else { cache::path() },
        }
    }
}

impl LocalLibrary {
    fn batch(&self, folders: Vec<String>, mode: ScanMode) -> Arc<Batch> {
        let mut current = self.current.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(mode, ScanMode::Reuse)
            && let Some(active) = current.as_ref().filter(|s| s.folders == folders)
        {
            return active.clone();
        }
        // 若上一批还在扫描，回退到全树扫描，避免丢弃上一批变更。
        let changes = match mode {
            ScanMode::Changed(dirs) => current
                .as_ref()
                .filter(|s| s.folders == folders)
                .and_then(|s| s.index.get())
                .map(|index| (index.clone(), dirs)),
            _ => None,
        };
        let batch = Arc::new(Batch {
            changes: Mutex::new(changes),
            folders,
            index: OnceLock::new(),
        });
        *current = Some(batch.clone());
        batch
    }

    fn is_current(&self, batch: &Arc<Batch>) -> bool {
        self.current
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|active| Arc::ptr_eq(active, batch))
    }

    fn load(&self, batch: &Arc<Batch>) -> Arc<Index> {
        batch
            .index
            .get_or_init(|| {
                let changes = batch
                    .changes
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .take();
                let (tracks, directories) = changes
                    .and_then(|(index, dirs)| {
                        scan::refresh_dirs(&index, &dirs)
                            .map(|tracks| (tracks, index.directories.clone()))
                    })
                    .unwrap_or_else(|| {
                        let cached = self.cache.as_deref().map(cache::read).unwrap_or_default();
                        let (tracks, dirs) = scan::scan_with_dirs(&batch.folders, &cached);
                        (tracks, Arc::new(dirs))
                    });
                // 只在最终检查与原子替换之间持锁。缓存不可写时仍允许浏览。
                if let Some(path) = &self.cache
                    && let Ok(pending) = cache::Pending::stage(path, &tracks)
                {
                    let current = self.current.lock().unwrap_or_else(|e| e.into_inner());
                    if current
                        .as_ref()
                        .is_some_and(|active| Arc::ptr_eq(active, batch))
                    {
                        let _ = pending.commit();
                    }
                }
                let mut index = Index::new(tracks);
                index.directories = directories;
                Arc::new(index)
            })
            .clone()
    }

    /// 立即启动任务，调用方等待时再次核对批次。None 表示结果已过期。
    pub fn start<T: Send + 'static, F: FnOnce(Arc<Index>) -> T + Send + 'static>(
        &self,
        runtime: &Handle,
        folders: Vec<String>,
        mode: ScanMode,
        project: F,
    ) -> impl Future<Output = Option<Result<T, JoinError>>> + use<T, F> {
        let batch = self.batch(folders, mode);
        let worker = batch.clone();
        let library = self.clone();
        let task = runtime.spawn_blocking(move || project(library.load(&worker)));
        let library = self.clone();
        async move {
            let result = task.await;
            library.is_current(&batch).then_some(result)
        }
    }

    pub fn cached_track_count(&self) -> usize {
        self.current
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .and_then(|b| b.index.get())
            .map_or(0, |i| i.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local::tests::TestDir;
    use std::fs;

    #[test]
    fn stale_scan_cannot_replace_newer_memory_or_disk_cache() {
        let dir = TestDir::new();
        let path = dir.0.join("library.json");
        let library = LocalLibrary {
            cache: Some(path.clone()),
            ..Default::default()
        };
        let mut folders = Vec::new();
        for name in ["A", "B"] {
            let folder = dir.0.join(name);
            fs::create_dir(&folder).unwrap();
            fs::write(folder.join("song.mp3"), b"test").unwrap();
            folders.push(folder.to_string_lossy().into_owned());
        }
        let old = library.batch(folders[..1].to_vec(), ScanMode::Refresh);
        let latest = library.batch(folders.clone(), ScanMode::Refresh);
        assert!(Arc::ptr_eq(
            &latest,
            &library.batch(folders.clone(), ScanMode::Reuse)
        ));
        assert_eq!(library.load(&latest).len(), 2);
        assert_eq!(library.load(&old).len(), 1);
        assert!(!library.is_current(&old));
        assert_eq!(library.cached_track_count(), 2);
        assert_eq!(cache::read(&path).len(), 2);
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 3);
        let refreshed = library.batch(folders, ScanMode::Refresh);
        assert!(!library.is_current(&latest));
        assert!(library.is_current(&refreshed));
    }

    #[test]
    fn overlapping_readers_share_the_index_and_refresh_invalidates_pending_results() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let library = LocalLibrary::default();
        let read = |mode| library.start(rt.handle(), Vec::new(), mode, std::convert::identity);
        let first = read(ScanMode::Reuse);
        let second = read(ScanMode::Reuse);
        let a = rt.block_on(first).unwrap().unwrap();
        let b = rt.block_on(second).unwrap().unwrap();
        assert!(Arc::ptr_eq(&a, &b));
        let stale = read(ScanMode::Reuse);
        let refresh = read(ScanMode::Refresh);
        assert!(rt.block_on(stale).is_none());
        let c = rt.block_on(refresh).unwrap().unwrap();
        assert!(!Arc::ptr_eq(&a, &c));
        assert!(Arc::ptr_eq(
            &c,
            &rt.block_on(read(ScanMode::Reuse)).unwrap().unwrap()
        ));
    }

    #[test]
    fn library_remains_available_when_cache_is_unwritable() {
        let dir = TestDir::new();
        fs::write(dir.0.join("song.mp3"), b"test").unwrap();
        let blocked = dir.0.join("not-a-directory");
        fs::write(&blocked, "keep").unwrap();
        let library = LocalLibrary {
            cache: Some(blocked.join("cache.json")),
            ..Default::default()
        };
        let batch = library.batch(vec![dir.0.to_string_lossy().into_owned()], ScanMode::Reuse);
        assert_eq!(library.load(&batch).len(), 1);
        assert_eq!(fs::read_to_string(blocked).unwrap(), "keep");
    }

    #[test]
    fn incremental_scan_limits_reads_to_dirty_directories_and_falls_back_if_interrupted() {
        let dir = TestDir::new();
        let sub = dir.0.join("sub");
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join("keep.mp3"), b"test").unwrap();
        let library = LocalLibrary::default();
        let batch = |mode| library.batch(vec![dir.0.to_string_lossy().into_owned()], mode);
        let first = library.load(&batch(ScanMode::Reuse));
        assert_eq!(first.directories.len(), 2);
        fs::write(dir.0.join("added.mp3"), b"test").unwrap();
        fs::remove_file(sub.join("keep.mp3")).unwrap();
        let second = library.load(&batch(ScanMode::Changed(HashSet::from([dir.0.clone()]))));
        assert_eq!(second.len(), 2);
        assert!(Arc::ptr_eq(&first.directories, &second.directories));
        let interrupted = batch(ScanMode::Changed(HashSet::from([sub])));
        let next = batch(ScanMode::Changed(HashSet::from([dir.0.clone()])));
        assert_eq!(library.load(&next).len(), 1);
        assert!(!library.is_current(&interrupted));
    }
}
