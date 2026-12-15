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
    liked_page(api, client, cursor, credential, 40).await
}

async fn liked_page(
    api: &Api,
    client: &qqmusic_api::Client,
    cursor: u64,
    credential: Option<&Credential>,
    limit: u32,
) -> Result<Content> {
    let mut output = Content::default();
    let cred = credential.ok_or_else(|| Error::new("请先登录 QQ 音乐"))?;
    let page_resp = read_page(
        client,
        cred,
        AccountRead::FavoriteSongs,
        cursor,
        limit,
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

pub(super) async fn liked_all(
    api: &Api,
    client: &qqmusic_api::Client,
    credential: Option<&Credential>,
    progress: tokio::sync::watch::Sender<usize>,
) -> Result<Content> {
    collect_liked(
        |offset| liked_page(api, client, offset, credential, 100),
        progress,
    )
    .await
}

// 全局排序必须读完所有页，保留服务端原始顺序供切回“最近收藏”时使用。
async fn collect_liked<F: Future<Output = Result<Content>>>(
    mut fetch: impl FnMut(u64) -> F,
    progress: tokio::sync::watch::Sender<usize>,
) -> Result<Content> {
    let mut output = Content::default();
    let mut seen = HashSet::new();
    let mut offset = 0;
    loop {
        let page = fetch(offset).await?;
        output.tracks.extend(
            page.tracks
                .into_iter()
                .filter(|t| seen.insert(t.mid.clone())),
        );
        progress.send_replace(output.tracks.len());
        match page.next {
            None => return Ok(output),
            Some(next) if next > offset => offset = next,
            _ => return Err(Error::new("收藏列表分页未前进，请重试")),
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        catalog::{Track, sort_liked_tracks},
        settings::LikedSort,
    };

    #[test]
    fn liked_sort_reads_past_twenty_pages_and_preserves_default_order() {
        let (tx, rx) = tokio::sync::watch::channel(0);
        let mut requests = Vec::new();
        let content = tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(collect_liked(
                |offset| {
                    requests.push(offset);
                    let end = (offset + 100).min(2051);
                    let tracks = (offset..end)
                        .map(|n| Track {
                            mid: n.to_string(),
                            title: format!("{:04}", 2051 - n),
                            artist: String::new(),
                            album: String::new(),
                            seconds: 0,
                            thumbnail: String::new(),
                            cover: String::new(),
                            id: None,
                            song_type: 0,
                            local_path: None,
                        })
                        .collect();
                    std::future::ready(Ok(Content {
                        tracks,
                        next: (end < 2051).then_some(end),
                        ..Default::default()
                    }))
                },
                tx,
            ))
            .unwrap();
        assert_eq!(requests, (0..=2000).step_by(100).collect::<Vec<_>>());
        assert_eq!(*rx.borrow(), 2051);
        assert!(!content.partial && content.next.is_none());
        for sort in [LikedSort::Oldest, LikedSort::Title, LikedSort::Default] {
            let mut visible = content.tracks.clone();
            sort_liked_tracks(&mut visible, sort);
            assert_eq!(visible.len(), 2051);
            assert_eq!(
                visible[0].mid,
                if sort == LikedSort::Default {
                    "0"
                } else {
                    "2050"
                }
            );
        }
    }

    #[test]
    fn stalled_liked_cursor_does_not_publish_incomplete_snapshot() {
        let (tx, _) = tokio::sync::watch::channel(0);
        let result = tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(collect_liked(
                |offset| {
                    std::future::ready(Ok(Content {
                        next: Some(offset),
                        ..Default::default()
                    }))
                },
                tx,
            ));
        assert!(result.is_err());
    }
}
