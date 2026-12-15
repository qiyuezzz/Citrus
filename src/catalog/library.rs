//! 加载收藏歌曲及歌单详情，区分自建歌单目录和公开歌单标识。

use std::collections::HashSet;

use super::{Content, convert_songs, valid_songs};
use crate::api::{Api, Error, Result};
use qqmusic_api::Credential;

use qqmusic_api::{
    CancellationToken,
    account::{AccountRead, read_page},
    models::songlist::GetSonglistDetailResponse,
};
use serde_json::Value;

pub(super) async fn liked(
    api: &Api,
    client: &qqmusic_api::Client,
    cursor: u64,
    credential: Option<&Credential>,
) -> Result<Content> {
    let mut output = Content::default();
    let cred = credential.ok_or_else(|| Error::new("请先登录 QQ 音乐"))?;
    let page_resp = read_page(
        client,
        cred,
        AccountRead::FavoriteSongs,
        cursor,
        40,
        CancellationToken::new(),
    )
    .await
    .map_err(Error::from_qm)?;
    let songs = valid_songs(crate::api::parse_liked_page_songs(
        &page_resp.compatibility_json().map_err(Error::from_qm)?,
    )?);
    api.remember_liked_songs(cred.musicid, &songs);
    output.tracks = convert_songs(api, songs);
    output.next = page_resp.next_offset;
    Ok(output)
}

const MAX_SORTED_LIKED_PAGES: usize = 20;

pub(super) async fn liked_all(
    api: &Api,
    client: &qqmusic_api::Client,
    credential: Option<&Credential>,
) -> Result<Content> {
    let cred = credential.ok_or_else(|| Error::new("请先登录 QQ 音乐"))?;
    let mut tracks = Vec::new();
    let mut seen = HashSet::new();
    let mut offset = 0u64;
    let mut complete = false;

    for _ in 0..MAX_SORTED_LIKED_PAGES {
        let page_resp = read_page(
            client,
            cred,
            AccountRead::FavoriteSongs,
            offset,
            100,
            CancellationToken::new(),
        )
        .await
        .map_err(Error::from_qm)?;
        let songs = valid_songs(crate::api::parse_liked_page_songs(
            &page_resp.compatibility_json().map_err(Error::from_qm)?,
        )?);
        api.remember_liked_songs(cred.musicid, &songs);
        for track in convert_songs(api, songs) {
            if seen.insert(track.mid.clone()) {
                tracks.push(track);
            }
        }
        match page_resp.next_offset {
            Some(next) if next > offset => offset = next,
            _ => {
                complete = true;
                break;
            }
        }
    }

    Ok(Content {
        tracks,
        cards: Vec::new(),
        next: None,
        partial: !complete,
    })
}

pub(super) async fn playlist(
    api: &Api,
    client: &qqmusic_api::Client,
    cursor: u64,
    credential: Option<&Credential>,
    id: &str,
    dir_id: Option<u64>,
) -> Result<Content> {
    let mut output = Content::default();
    // 自建歌单需要账号和目录编号。收藏的公开歌单只使用歌单 ID。
    if let (Some(cred), Some(dir_id)) = (credential, dir_id) {
        let page_resp = read_page(
            client,
            cred,
            AccountRead::OwnedPlaylistTracks {
                tid: id.to_owned(),
                dir_id,
            },
            cursor,
            40,
            CancellationToken::new(),
        )
        .await
        .map_err(Error::from_qm)?;
        let envelope: Value =
            serde_json::from_slice(&page_resp.compatibility_json().map_err(Error::from_qm)?)
                .map_err(|_| Error::new("歌单详情解析失败"))?;
        let data = envelope
            .pointer("/req/data")
            .or_else(|| envelope.pointer("/req_0/data"))
            .ok_or_else(|| Error::new("歌单结构已变化"))?;
        let detail: GetSonglistDetailResponse =
            serde_json::from_value(data.clone()).map_err(|_| Error::new("歌单歌曲解析失败"))?;
        let songs = valid_songs(detail.songs);
        output.tracks = convert_songs(api, songs);
        output.next = page_resp.next_offset;
    } else {
        let songlist_id: i64 = id.parse().map_err(|_| Error::new("无效的歌单标识"))?;
        let page_num = (cursor / 40 + 1) as i64;
        let detail = client
            .songlist
            .get_detail(songlist_id, 0, 40, page_num, false, false, false)
            .await
            .map_err(Error::from_qm)?;
        let fetched = detail.songs.len() as u64;
        let songs = valid_songs(detail.songs);
        output.tracks = convert_songs(api, songs);
        let more = detail.hasmore > 0 || (cursor + fetched < detail.total.max(0) as u64);
        output.next = (more && fetched > 0).then_some(cursor + fetched);
    }
    Ok(output)
}
