//! 按账号缓存自建与收藏歌单，协调歌单增删改、曲目增删以及收藏写入与确认。

use super::{Api, Error, Result};
use qqmusic_api::account::{
    AccountRead, AccountWrite, WriteOutcome, classify_write_reply, read_page, write, write_checked,
};
use qqmusic_api::{CancellationToken, Credential};
use serde_json::Value;

const MAX_PLAYLIST_PAGES: usize = 10;
const MAX_PLAYLIST_NAME_CHARS: usize = 60;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnedPlaylist {
    pub id: String,
    pub tid: i64,
    pub dir_id: u64,
    pub name: String,
    pub description: String,
    pub picture_url: String,
    pub tag_list: String,
    pub cover: String,
    pub track_count: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollectedPlaylist {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaylistRelation {
    Owned { dir_id: u64 },
    External { collected: bool },
}

#[derive(Default)]
pub(super) struct PlaylistCache {
    musicid: i64,
    owned_loaded: bool,
    owned: Vec<OwnedPlaylist>,
    collected_loaded: bool,
    collected: Vec<CollectedPlaylist>,
}

impl PlaylistCache {
    fn reset_for(&mut self, musicid: i64) {
        if self.musicid != musicid {
            self.musicid = musicid;
            self.owned_loaded = false;
            self.owned.clear();
            self.collected_loaded = false;
            self.collected.clear();
        }
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    fn set_owned(&mut self, musicid: i64, owned: Vec<OwnedPlaylist>) {
        self.reset_for(musicid);
        self.owned_loaded = true;
        self.owned = owned;
    }

    fn set_collected(&mut self, musicid: i64, collected: Vec<CollectedPlaylist>) {
        self.reset_for(musicid);
        self.collected_loaded = true;
        self.collected = collected;
    }

    fn add_owned(&mut self, musicid: i64, playlist: OwnedPlaylist) {
        self.reset_for(musicid);
        if let Some(existing) = self.owned.iter_mut().find(|p| p.dir_id == playlist.dir_id) {
            *existing = playlist;
        } else {
            self.owned.insert(0, playlist);
        }
    }

    fn rename_owned(&mut self, musicid: i64, dir_id: u64, new_name: &str) {
        if self.musicid != musicid {
            return;
        }
        if let Some(playlist) = self.owned.iter_mut().find(|p| p.dir_id == dir_id) {
            playlist.name = new_name.to_owned();
        }
    }

    fn remove_owned(&mut self, musicid: i64, dir_id: u64) {
        if self.musicid != musicid {
            return;
        }
        self.owned.retain(|p| p.dir_id != dir_id);
    }

    fn adjust_track_count(&mut self, musicid: i64, dir_id: u64, add: bool) {
        if self.musicid != musicid {
            return;
        }
        if let Some(playlist) = self.owned.iter_mut().find(|p| p.dir_id == dir_id) {
            if add {
                playlist.track_count = playlist.track_count.saturating_add(1);
            } else {
                playlist.track_count = playlist.track_count.saturating_sub(1);
            }
        }
    }

    fn set_collected_playlist(&mut self, musicid: i64, id: &str, name: &str, collected: bool) {
        self.reset_for(musicid);
        if collected {
            if let Some(existing) = self.collected.iter_mut().find(|p| p.id == id) {
                if !name.trim().is_empty() {
                    existing.name = name.to_owned();
                }
            } else {
                let display_name = if name.trim().is_empty() {
                    "未命名歌单".to_owned()
                } else {
                    name.to_owned()
                };
                self.collected.insert(
                    0,
                    CollectedPlaylist {
                        id: id.to_owned(),
                        name: display_name,
                    },
                );
            }
        } else {
            self.collected.retain(|p| p.id != id);
        }
    }
}

impl Api {
    pub async fn owned_playlists(
        &self,
        credential: &Credential,
        force_refresh: bool,
    ) -> Result<Vec<OwnedPlaylist>> {
        if !force_refresh {
            let cache = self
                .playlist_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if cache.musicid == credential.musicid && cache.owned_loaded {
                return Ok(cache.owned.clone());
            }
        }

        let client = self.client_for(Some(credential))?;
        let mut owned = Vec::new();
        let mut offset = 0u64;

        for _ in 0..MAX_PLAYLIST_PAGES {
            let page = read_page(
                &client,
                credential,
                AccountRead::OwnedPlaylists,
                offset,
                50,
                CancellationToken::new(),
            )
            .await
            .map_err(Error::from_qm)?;
            let bytes = page.compatibility_json().map_err(Error::from_qm)?;
            let json: Value =
                serde_json::from_slice(&bytes).map_err(|_| Error::new("自建歌单解析失败"))?;
            let rows = owned_rows_from_envelope(&json);
            owned.extend(parse_owned_playlist_rows(rows));
            match page.next_offset {
                Some(next) if next > offset => offset = next,
                _ => break,
            }
        }

        let mut cache = self
            .playlist_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        cache.set_owned(credential.musicid, owned.clone());
        Ok(owned)
    }

    pub async fn collected_playlists(
        &self,
        credential: &Credential,
        force_refresh: bool,
    ) -> Result<Vec<CollectedPlaylist>> {
        if credential.encrypt_uin.trim().is_empty() {
            return Ok(Vec::new());
        }
        if !force_refresh {
            let cache = self
                .playlist_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if cache.musicid == credential.musicid && cache.collected_loaded {
                return Ok(cache.collected.clone());
            }
        }

        let client = self.client_for(Some(credential))?;
        let mut collected = Vec::new();
        let mut offset = 0u64;

        for _ in 0..MAX_PLAYLIST_PAGES {
            let page = read_page(
                &client,
                credential,
                AccountRead::CollectedPlaylists,
                offset,
                50,
                CancellationToken::new(),
            )
            .await
            .map_err(Error::from_qm)?;
            let bytes = page.compatibility_json().map_err(Error::from_qm)?;
            let json: Value =
                serde_json::from_slice(&bytes).map_err(|_| Error::new("收藏歌单解析失败"))?;
            let rows = collected_rows_from_envelope(&json);
            collected.extend(parse_collected_playlist_rows(rows));
            match page.next_offset {
                Some(next) if next > offset => offset = next,
                _ => break,
            }
        }

        let mut cache = self
            .playlist_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        cache.set_collected(credential.musicid, collected.clone());
        Ok(collected)
    }

    pub async fn sidebar_playlists(
        &self,
        credential: &Credential,
        force_refresh: bool,
    ) -> Result<(Vec<OwnedPlaylist>, Vec<CollectedPlaylist>)> {
        let owned = self.owned_playlists(credential, force_refresh).await?;
        let collected = match self.collected_playlists(credential, force_refresh).await {
            Ok(list) => list,
            Err(err) if err.auth_expired => return Err(err),
            Err(_) => Vec::new(),
        };
        Ok((owned, collected))
    }

    pub async fn playlist_relation(
        &self,
        playlist_id: &str,
        credential: &Credential,
    ) -> Result<PlaylistRelation> {
        match self.owned_playlists(credential, false).await {
            Ok(owned) => {
                if let Some(found) = owned.into_iter().find(|p| p.id == playlist_id) {
                    return Ok(PlaylistRelation::Owned {
                        dir_id: found.dir_id,
                    });
                }
            }
            Err(err) if err.auth_expired => return Err(err),
            Err(_) => {}
        }

        let collected = self
            .collected_playlists(credential, false)
            .await?
            .iter()
            .any(|p| p.id == playlist_id);
        Ok(PlaylistRelation::External { collected })
    }

    pub async fn create_playlist(
        &self,
        name: &str,
        credential: &Credential,
    ) -> Result<Option<OwnedPlaylist>> {
        let trimmed = validate_playlist_name(name)?;
        let client = self.client_for(Some(credential))?;
        let operation = AccountWrite::CreatePlaylist {
            name: trimmed.clone(),
        };
        let reply = write(
            &client,
            credential,
            operation.clone(),
            CancellationToken::new(),
        )
        .await
        .map_err(Error::from_qm)?;
        let outcome = classify_write_reply(&operation, &reply).map_err(Error::from_qm)?;
        match outcome {
            WriteOutcome::Accepted => {
                if let Some(created) = parse_created_playlist(&reply.data, &trimmed) {
                    let mut cache = self
                        .playlist_cache
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    if cache.musicid == credential.musicid && cache.owned_loaded {
                        cache.add_owned(credential.musicid, created.clone());
                    } else {
                        cache.owned_loaded = false;
                    }
                    return Ok(Some(created));
                }
                if let Ok(list) = self.owned_playlists(credential, true).await {
                    return Ok(list.into_iter().find(|p| p.name == trimmed));
                }
                let mut cache = self
                    .playlist_cache
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if cache.musicid == credential.musicid {
                    cache.owned_loaded = false;
                }
                Ok(None)
            }
            WriteOutcome::Rejected => Err(Error::new("QQ 音乐未接受创建歌单操作")),
            WriteOutcome::Unknown => {
                if let Ok(list) = self.owned_playlists(credential, true).await
                    && let Some(found) = list.into_iter().find(|p| p.name == trimmed)
                {
                    return Ok(Some(found));
                }
                Err(Error::new("创建歌单结果暂无法确认，请刷新查看"))
            }
        }
    }

    pub async fn rename_playlist(
        &self,
        dir_id: u64,
        new_name: &str,
        credential: &Credential,
    ) -> Result<()> {
        if dir_id == 0 || dir_id == 201 {
            return Err(Error::new("该歌单不支持重命名"));
        }
        let trimmed = validate_playlist_name(new_name)?;
        let (description, picture_url, tag_list) = {
            let cached = {
                let cache = self
                    .playlist_cache
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if cache.musicid == credential.musicid {
                    cache.owned.iter().find(|p| p.dir_id == dir_id).map(|p| {
                        (
                            p.description.clone(),
                            p.picture_url.clone(),
                            p.tag_list.clone(),
                        )
                    })
                } else {
                    None
                }
            };
            match cached {
                Some(fields) => fields,
                None => match self.owned_playlists(credential, false).await {
                    Ok(list) => list
                        .into_iter()
                        .find(|p| p.dir_id == dir_id)
                        .map(|p| (p.description, p.picture_url, p.tag_list))
                        .unwrap_or_default(),
                    Err(err) if err.auth_expired => return Err(err),
                    Err(_) => Default::default(),
                },
            }
        };

        let client = self.client_for(Some(credential))?;
        let outcome = write_checked(
            &client,
            credential,
            AccountWrite::EditPlaylist {
                dir_id: dir_id as i64,
                mask: 1,
                name: trimmed.clone(),
                description,
                picture_url,
                tag_list,
            },
            CancellationToken::new(),
        )
        .await
        .map_err(Error::from_qm)?;
        match outcome {
            WriteOutcome::Accepted => {
                self.playlist_cache
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .rename_owned(credential.musicid, dir_id, &trimmed);
                Ok(())
            }
            WriteOutcome::Rejected => Err(Error::new("QQ 音乐未接受重命名操作")),
            WriteOutcome::Unknown => {
                if let Ok(list) = self.owned_playlists(credential, true).await
                    && list.iter().any(|p| p.dir_id == dir_id && p.name == trimmed)
                {
                    return Ok(());
                }
                Err(Error::new("重命名结果暂无法确认，请刷新查看"))
            }
        }
    }

    pub async fn delete_playlist(&self, dir_id: u64, credential: &Credential) -> Result<()> {
        if dir_id == 0 || dir_id == 201 {
            return Err(Error::new("该歌单不支持删除"));
        }
        let client = self.client_for(Some(credential))?;
        let outcome = write_checked(
            &client,
            credential,
            AccountWrite::DeletePlaylist {
                dir_id: dir_id as i64,
            },
            CancellationToken::new(),
        )
        .await
        .map_err(Error::from_qm)?;
        match outcome {
            WriteOutcome::Accepted => {
                self.playlist_cache
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove_owned(credential.musicid, dir_id);
                Ok(())
            }
            WriteOutcome::Rejected => Err(Error::new("QQ 音乐未接受删除歌单操作")),
            WriteOutcome::Unknown => {
                if let Ok(list) = self.owned_playlists(credential, true).await
                    && !list.iter().any(|p| p.dir_id == dir_id)
                {
                    return Ok(());
                }
                Err(Error::new("删除歌单结果暂无法确认，请刷新查看"))
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn update_playlist_track(
        &self,
        dir_id: u64,
        tid: i64,
        mid: &str,
        id: Option<i64>,
        song_type: i64,
        add: bool,
        credential: &Credential,
    ) -> Result<()> {
        if dir_id == 0 || dir_id == 201 {
            return Err(Error::new("请使用红心按钮操作收藏列表"));
        }
        let (song_id, resolved_song_type) = match id.filter(|id| *id > 0) {
            Some(id) => (id, song_type.max(0)),
            None => {
                let song = self.song(mid).await?;
                if song.id <= 0 {
                    return Err(Error::new("该歌曲暂不支持添加到歌单"));
                }
                (song.id, song.r#type.max(0))
            }
        };

        let client = self.client_for(Some(credential))?;
        let outcome = write_checked(
            &client,
            credential,
            AccountWrite::PlaylistTracks {
                add,
                dir_id: dir_id as i64,
                tid: tid.max(0),
                songs: vec![(song_id, resolved_song_type)],
            },
            CancellationToken::new(),
        )
        .await
        .map_err(Error::from_qm)?;
        match outcome {
            WriteOutcome::Accepted => {
                self.playlist_cache
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .adjust_track_count(credential.musicid, dir_id, add);
                Ok(())
            }
            WriteOutcome::Rejected => Err(Error::new(if add {
                "该歌曲可能已在歌单中，或 QQ 音乐拒绝了此操作"
            } else {
                "QQ 音乐未接受移除歌曲操作"
            })),
            WriteOutcome::Unknown => Err(Error::new("歌单修改结果暂无法确认，请刷新查看")),
        }
    }

    pub async fn set_playlist_collected(
        &self,
        playlist_id: &str,
        playlist_name: &str,
        collect: bool,
        credential: &Credential,
    ) -> Result<()> {
        let numeric_id: i64 = playlist_id
            .trim()
            .parse()
            .ok()
            .filter(|id| *id > 0)
            .ok_or_else(|| Error::new("无效的歌单标识"))?;
        if credential.encrypt_uin.trim().is_empty() {
            return Err(Error::new("当前账号缺少加密标识，请重新登录后再试"));
        }
        let client = self.client_for(Some(credential))?;
        let outcome = write_checked(
            &client,
            credential,
            AccountWrite::CollectPlaylist {
                collect,
                playlist_id: numeric_id,
            },
            CancellationToken::new(),
        )
        .await
        .map_err(Error::from_qm)?;
        match outcome {
            WriteOutcome::Accepted => {
                self.playlist_cache
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .set_collected_playlist(
                        credential.musicid,
                        playlist_id,
                        playlist_name,
                        collect,
                    );
                Ok(())
            }
            WriteOutcome::Rejected => Err(Error::new(if collect {
                "QQ 音乐未接受收藏歌单操作"
            } else {
                "QQ 音乐未接受取消收藏操作"
            })),
            WriteOutcome::Unknown => {
                if let Ok(list) = self.collected_playlists(credential, true).await
                    && list.iter().any(|p| p.id == playlist_id) == collect
                {
                    return Ok(());
                }
                Err(Error::new("收藏歌单结果暂无法确认，请刷新查看"))
            }
        }
    }
}

pub fn validate_playlist_name(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(Error::new("歌单名称不能为空"));
    }
    if trimmed.chars().count() > MAX_PLAYLIST_NAME_CHARS {
        return Err(Error::new("歌单名称最多 60 个字符"));
    }
    Ok(trimmed.to_owned())
}

fn owned_rows_from_envelope(json: &Value) -> &[Value] {
    json.pointer("/req/data/v_playlist")
        .or_else(|| json.pointer("/req/data/playlist"))
        .or_else(|| json.pointer("/req_0/data/v_playlist"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

fn collected_rows_from_envelope(json: &Value) -> &[Value] {
    json.pointer("/req/data/v_list")
        .or_else(|| json.pointer("/req/data/v_playlist"))
        .or_else(|| json.pointer("/req_0/data/v_list"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

fn parse_owned_playlist_rows(rows: &[Value]) -> Vec<OwnedPlaylist> {
    rows.iter()
        .filter_map(|item| {
            let dir_id = number(&item["dirId"])
                .or_else(|| number(&item["dirid"]))
                .filter(|d| *d > 0 && *d < 200)?;
            let mode = number(&item["dirType"]).unwrap_or(0);
            if mode != 0 {
                return None;
            }
            let id = ["tid", "dissid", "dissId", "disstid", "id"]
                .iter()
                .find_map(|key| ident(&item[key]))?;
            let tid = id.parse::<i64>().unwrap_or(0);
            let raw_name = text(item, &["dirName", "title", "dissname", "diss_name", "name"]);
            let name = if raw_name.trim().is_empty() {
                "未命名歌单".to_owned()
            } else {
                raw_name
            };
            let description = text(item, &["desc", "description"]);
            let picture_url = text(
                item,
                &[
                    "picUrl",
                    "picurl",
                    "bigpicUrl",
                    "cover",
                    "diss_cover",
                    "diss_pic",
                    "logo",
                ],
            );
            let tag_list = item["tagNameList"]
                .as_array()
                .map(|tags| {
                    tags.iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|t| !t.is_empty())
                        .collect::<Vec<_>>()
                        .join(",")
                })
                .unwrap_or_default();
            let track_count = ["trackCount", "songnum", "songNum", "song_count", "song_cnt"]
                .iter()
                .find_map(|key| number(&item[key]))
                .unwrap_or(0);
            Some(OwnedPlaylist {
                id,
                tid,
                dir_id,
                name,
                description,
                picture_url: picture_url.clone(),
                tag_list,
                cover: picture_url,
                track_count,
            })
        })
        .collect()
}

fn parse_collected_playlist_rows(rows: &[Value]) -> Vec<CollectedPlaylist> {
    rows.iter()
        .filter_map(|item| {
            let id = ["tid", "dissid", "dissId", "disstid", "id"]
                .iter()
                .find_map(|key| ident(&item[key]))?;
            let raw_name = text(item, &["dirName", "title", "dissname", "diss_name", "name"]);
            let name = if raw_name.trim().is_empty() {
                "未命名歌单".to_owned()
            } else {
                raw_name
            };
            Some(CollectedPlaylist { id, name })
        })
        .collect()
}

fn parse_created_playlist(data: &Value, fallback_name: &str) -> Option<OwnedPlaylist> {
    let result = data.get("result")?;
    let dir_id = number(&result["dirId"]).or_else(|| number(&result["dirid"]))?;
    if dir_id == 0 || dir_id == 201 {
        return None;
    }
    let tid = number(&result["tid"])
        .and_then(|v| i64::try_from(v).ok())
        .unwrap_or(0);
    let id = if tid > 0 {
        tid.to_string()
    } else {
        dir_id.to_string()
    };
    let name = text(result, &["dirName", "title", "name"]);
    let name = if name.trim().is_empty() {
        fallback_name.to_owned()
    } else {
        name
    };
    Some(OwnedPlaylist {
        id,
        tid,
        dir_id,
        name,
        description: String::new(),
        picture_url: String::new(),
        tag_list: String::new(),
        cover: String::new(),
        track_count: 0,
    })
}

fn text(value: &Value, keys: &[&str]) -> String {
    keys.iter()
        .filter_map(|key| value[key].as_str())
        .find(|text| !text.trim().is_empty())
        .unwrap_or_default()
        .to_owned()
}

fn number(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}

fn ident(value: &Value) -> Option<String> {
    number(value).filter(|id| *id > 0).map(|id| id.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn playlist_cache_tracks_mutations_and_account_switches() {
        let mut cache = PlaylistCache::default();
        cache.set_owned(
            101,
            vec![OwnedPlaylist {
                id: "1001".into(),
                tid: 1001,
                dir_id: 3,
                name: "Night".into(),
                description: String::new(),
                picture_url: String::new(),
                tag_list: String::new(),
                cover: String::new(),
                track_count: 5,
            }],
        );
        cache.set_collected(
            101,
            vec![CollectedPlaylist {
                id: "2002".into(),
                name: "Fav".into(),
            }],
        );

        cache.rename_owned(101, 3, "Late Night");
        assert_eq!(cache.owned[0].name, "Late Night");

        cache.adjust_track_count(101, 3, true);
        assert_eq!(cache.owned[0].track_count, 6);
        cache.adjust_track_count(101, 3, false);
        assert_eq!(cache.owned[0].track_count, 5);

        cache.set_collected_playlist(101, "3003", "Radio Mix", true);
        assert!(
            cache
                .collected
                .iter()
                .any(|p| p.id == "3003" && p.name == "Radio Mix")
        );
        cache.set_collected_playlist(101, "2002", "", false);
        assert!(!cache.collected.iter().any(|p| p.id == "2002"));

        cache.remove_owned(101, 3);
        assert!(cache.owned.is_empty());

        cache.set_owned(202, Vec::new());
        assert_eq!(cache.musicid, 202);
        assert!(!cache.collected_loaded);
        assert!(cache.collected.is_empty());

        cache.clear();
        assert_eq!(cache.musicid, 0);
        assert!(!cache.owned_loaded);
    }

    #[test]
    fn parses_owned_collected_and_created_playlists() {
        let owned_rows = [
            json!({"tid": 12, "dirId": 201, "dirName": "我喜欢"}),
            json!({"tid": 88, "dirId": 10, "dirType": 1, "dirName": "System"}),
            json!({
                "dissid": "42",
                "dirid": "3",
                "dirName": "Mix",
                "desc": "Chill",
                "picUrl": "https://example.com/a.jpg",
                "tagNameList": ["流行", "安静"],
                "songnum": 9
            }),
        ];
        let owned = parse_owned_playlist_rows(&owned_rows);
        assert_eq!(owned.len(), 1);
        assert_eq!(owned[0].id, "42");
        assert_eq!(owned[0].tid, 42);
        assert_eq!(owned[0].dir_id, 3);
        assert_eq!(owned[0].name, "Mix");
        assert_eq!(owned[0].description, "Chill");
        assert_eq!(owned[0].picture_url, "https://example.com/a.jpg");
        assert_eq!(owned[0].tag_list, "流行,安静");
        assert_eq!(owned[0].track_count, 9);

        let collected_rows = [
            json!({"dissid": "99", "dissname": "Jazz"}),
            json!({"tid": 0, "title": "Invalid"}),
            json!({"tid": 77}),
        ];
        assert_eq!(
            parse_collected_playlist_rows(&collected_rows),
            vec![
                CollectedPlaylist {
                    id: "99".into(),
                    name: "Jazz".into()
                },
                CollectedPlaylist {
                    id: "77".into(),
                    name: "未命名歌单".into()
                }
            ]
        );

        let created = parse_created_playlist(
            &json!({"retCode": 0, "result": {"tid": 9, "dirId": 30, "dirName": "New"}}),
            "Fallback",
        )
        .unwrap();
        assert_eq!(created.id, "9");
        assert_eq!(created.tid, 9);
        assert_eq!(created.dir_id, 30);
        assert_eq!(created.name, "New");
    }

    #[test]
    fn validates_playlist_names() {
        assert!(validate_playlist_name("").is_err());
        assert!(validate_playlist_name("   \n\t ").is_err());
        assert!(validate_playlist_name(&"a".repeat(61)).is_err());
        assert_eq!(validate_playlist_name("  歌单 A ").unwrap(), "歌单 A");
    }
}
