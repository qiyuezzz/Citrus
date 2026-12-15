//! 本地收藏和歌单保存文件路径。移出歌单或删除歌单不会修改音频文件。
use crate::{
    catalog::{Card, LocalTab, Page},
    storage,
};
use gtk::{gio, prelude::FileExt};
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, Serialize, Deserialize)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    pub paths: Vec<PathBuf>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Collections {
    pub favorites: Vec<PathBuf>,
    pub lists: Vec<Playlist>,
}

impl Collections {
    pub fn favorite(&self, path: &Path) -> bool {
        self.favorites.iter().any(|p| p == path)
    }
    pub fn toggle(&mut self, path: PathBuf) -> bool {
        if self.favorite(&path) {
            self.favorites.retain(|p| p != &path);
            false
        } else {
            self.favorites.insert(0, path);
            true
        }
    }

    fn valid_name(&self, name: &str, except: Option<&str>) -> Result<String, &'static str> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 60 {
            return Err("请输入 1 至 60 个字符的歌单名称");
        }
        if self
            .lists
            .iter()
            .any(|l| Some(l.id.as_str()) != except && l.name == name)
        {
            return Err("已有同名本地歌单");
        }
        Ok(name.to_owned())
    }

    pub fn create(&mut self, name: &str, paths: Vec<PathBuf>) -> Result<(), &'static str> {
        let name = self.valid_name(name, None)?;
        self.lists.push(Playlist {
            id: format!("{:016x}", rand::random::<u64>()),
            name,
            paths,
        });
        Ok(())
    }
    pub fn rename(&mut self, id: &str, name: &str) -> Result<(), &'static str> {
        let name = self.valid_name(name, Some(id))?;
        self.list_mut(id)?.name = name;
        Ok(())
    }
    pub fn delete(&mut self, id: &str) -> Result<(), &'static str> {
        let pos = self
            .lists
            .iter()
            .position(|l| l.id == id)
            .ok_or("歌单不存在")?;
        self.lists.remove(pos);
        Ok(())
    }
    fn list_mut(&mut self, id: &str) -> Result<&mut Playlist, &'static str> {
        self.lists
            .iter_mut()
            .find(|l| l.id == id)
            .ok_or("歌单不存在")
    }
    pub fn add(&mut self, id: &str, path: PathBuf) -> Result<(), &'static str> {
        let list = self.list_mut(id)?;
        if list.paths.contains(&path) {
            return Err("歌曲已在此歌单中");
        }
        list.paths.push(path);
        Ok(())
    }
    pub fn remove(&mut self, id: &str, path: &Path) -> Result<(), &'static str> {
        self.list_mut(id)?.paths.retain(|p| p != path);
        Ok(())
    }

    pub(super) fn cards(&self) -> Vec<Card> {
        self.lists
            .iter()
            .map(|list| Card {
                title: list.name.clone(),
                subtitle: format!("{} 首", list.paths.len()),
                icon: "folder-music-symbolic",
                cover: String::new(),
                search_terms: String::new(),
                target: Page::LocalGroup {
                    tab: LocalTab::Playlists,
                    key: list.id.clone(),
                    title: list.name.clone(),
                },
            })
            .collect()
    }
}

pub struct Store {
    path: Option<PathBuf>,
    data: RefCell<Option<Arc<Collections>>>,
}

impl Default for Store {
    fn default() -> Self {
        let path = storage::data_file("collections.json");
        if cfg!(test) {
            return Self {
                path: None,
                data: RefCell::new(Some(Default::default())),
            };
        }
        Self::open(path)
    }
}

impl Store {
    fn open(path: PathBuf) -> Self {
        let data = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice::<Collections>(&bytes).ok(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Some(Collections::default()),
            Err(_) => None,
        };
        Self {
            path: Some(path),
            data: RefCell::new(data.map(Arc::new)),
        }
    }
    pub fn snapshot(&self) -> Arc<Collections> {
        self.data.borrow().clone().unwrap_or_default()
    }
    pub fn update<T>(
        &self,
        edit: impl FnOnce(&mut Collections) -> Result<T, &'static str>,
    ) -> Result<T, &'static str> {
        let mut next = self
            .data
            .borrow()
            .clone()
            .ok_or("本地收藏与歌单文件读取失败，已保留原文件")?;
        let result = edit(Arc::make_mut(&mut next))?;
        if let Some(path) = &self.path {
            storage::save(path, &*next).map_err(|_| "本地收藏与歌单保存失败，请检查存储权限")?;
        }
        self.data.replace(Some(next));
        Ok(result)
    }
}

pub fn import_m3u(path: &Path) -> Result<Vec<PathBuf>, &'static str> {
    let parent = path.parent().ok_or("歌单路径无效")?;
    let text = fs::read_to_string(path)
        .map_err(|_| "无法读取歌单，请使用 UTF-8 编码的 M3U 或 M3U8 文件")?;
    let mut seen = HashSet::new();
    let mut paths = Vec::new();
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') || line.contains('\0') {
            continue;
        }
        let file = if line.starts_with("file://") {
            let Some(p) = gio::File::for_uri(line).path() else {
                continue;
            };
            p
        } else if line.contains("://") {
            continue;
        } else {
            parent.join(line)
        };
        if let Ok(p) = file.canonicalize()
            && super::scan::is_supported_audio(&p)
            && p.is_file()
            && seen.insert(p.clone())
        {
            paths.push(p);
        }
    }
    if paths.is_empty() {
        Err("歌单中没有可用的本地音频文件")
    } else {
        Ok(paths)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        local::{Index, LocalPageSnapshot, tests::TestDir},
        settings::LocalSort,
    };

    #[test]
    fn offline_edits_survive_reopen_and_failed_edits_are_atomic() {
        let dir = TestDir::new();
        let path = dir.0.join("collections.json");
        let audio = dir.0.join("曲目.mp3");
        fs::write(&audio, b"audio").unwrap();
        let store = Store::open(path.clone());
        assert!(store.update(|d| d.create("  ", vec![])).is_err());
        store.update(|d| d.create(" 测试 ", vec![])).unwrap();
        let old = store.snapshot();
        let id = &old.lists[0].id;
        assert!(store.update(|d| d.create("测试", vec![])).is_err());
        store
            .update(|d| {
                assert!(d.toggle(audio.clone()));
                d.rename(id, "改名")?;
                d.add(id, audio.clone())
            })
            .unwrap();
        assert!(store.update(|d| d.add(id, audio.clone())).is_err());
        assert_eq!(old.lists[0].name, "测试");
        let store = Store::open(path.clone());
        assert!(store.snapshot().favorite(&audio));
        assert_eq!(store.snapshot().lists[0].name, "改名");
        assert_eq!(
            store.snapshot().lists[0].paths,
            std::slice::from_ref(&audio)
        );
        store
            .update(|d| {
                assert!(!d.toggle(audio.clone()));
                d.remove(id, &audio)?;
                assert!(d.lists[0].paths.is_empty());
                d.delete(id)
            })
            .unwrap();
        assert!(Store::open(path).snapshot().lists.is_empty());
        assert_eq!(fs::read(audio).unwrap(), b"audio");
    }

    #[test]
    fn damaged_or_unwritable_collections_preserve_previous_data() {
        let dir = TestDir::new();
        let path = dir.0.join("collections.json");
        fs::write(&path, b"broken").unwrap();
        assert!(
            Store::open(path.clone())
                .update(|d| d.create("test", vec![]))
                .is_err()
        );
        assert_eq!(fs::read(&path).unwrap(), b"broken");
        fs::remove_file(&path).unwrap();
        let store = Store::open(path.clone());
        fs::create_dir(&path).unwrap();
        assert!(store.update(|d| d.create("test", vec![])).is_err());
        assert!(store.snapshot().lists.is_empty());
    }

    #[test]
    fn m3u_import_handles_utf8_uris_and_order_outside_library() {
        let dir = TestDir::new();
        let z = dir.0.join("Z 音乐.flac");
        let a = dir.0.join("A.mp3");
        let file = dir.0.join("mix.m3u8");
        for p in [&z, &a, &dir.0.join("image.jpg")] {
            fs::write(p, b"test").unwrap();
        }
        fs::write(&file,format!("\u{feff}#EXTM3U\r\n#EXTINF:10,test\r\n{}\r\nA.mp3\n./Z 音乐.flac\n{}\nmissing.mp3\nhttps://example.com/test.mp3\nimage.jpg",gio::File::for_path(&z).uri(),a.display())).unwrap();
        let paths = import_m3u(&file).unwrap();
        assert_eq!(paths, [z.clone(), a.clone()]);
        let mut data = Collections::default();
        data.create("mix", paths).unwrap();
        data.toggle(a.clone());
        let index = Arc::new(Index::new(vec![]));
        let list =
            LocalPageSnapshot::with_collections(index.clone(), &data.cards()[0].target, &data);
        let rows = list.query("", LocalSort::Title);
        assert_eq!(list.track(rows[0]).path, z);
        assert_eq!(list.track(rows[1]).path, a);
        assert_eq!(list.query("音乐", LocalSort::Artist), [rows[0]]);
        let favorites = LocalPageSnapshot::with_collections(
            index,
            &Page::Local {
                tab: LocalTab::Favorites,
            },
            &data,
        );
        assert_eq!(favorites.query("a.mp3", LocalSort::Album).len(), 1);
        fs::write(&file, b"#empty\n").unwrap();
        assert!(import_m3u(&file).is_err());
        fs::write(&file, [0xff]).unwrap();
        assert!(import_m3u(&file).is_err());
    }
}
