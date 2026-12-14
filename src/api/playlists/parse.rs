//! 兼容不同版本的歌单列表和创建响应。
use super::{CollectedPlaylist, OwnedPlaylist};
use serde_json::Value;

pub(super) fn owned_rows_from_envelope(json: &Value) -> &[Value] {
    json.pointer("/req/data/v_playlist")
        .or_else(|| json.pointer("/req/data/playlist"))
        .or_else(|| json.pointer("/req_0/data/v_playlist"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

pub(super) fn collected_rows_from_envelope(json: &Value) -> &[Value] {
    json.pointer("/req/data/v_list")
        .or_else(|| json.pointer("/req/data/v_playlist"))
        .or_else(|| json.pointer("/req_0/data/v_list"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

pub(super) fn parse_owned_playlist_rows(rows: &[Value]) -> Vec<OwnedPlaylist> {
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

pub(super) fn parse_collected_playlist_rows(rows: &[Value]) -> Vec<CollectedPlaylist> {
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

pub(super) fn parse_created_playlist(data: &Value, fallback_name: &str) -> Option<OwnedPlaylist> {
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
