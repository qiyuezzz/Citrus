//! 解析 QRC、LRC 和纯文本歌词，统一时间偏移、匹配译文并按播放位置查找当前行。

use qqmusic_api::{
    lyric_parser::{LyricFormat, ParsedLyric, parse_playback_lrc, parse_playback_qrc},
    models::lyric::{GetLyricResponse, decode_lyric_text},
};

const TRANSLATION_MATCH_TOLERANCE_MS: u64 = 200;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LyricEntry {
    pub start_ms: Option<u64>,
    pub text: String,
    pub translation: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrackLyrics {
    pub timed: bool,
    pub has_translation: bool,
    pub lines: Vec<LyricEntry>,
    pub plain_text: String,
}

impl TrackLyrics {
    pub fn from_response(resp: &GetLyricResponse) -> Option<Self> {
        let raw_lyric = decode_lyric_text(&resp.lyric)?;
        let parsed = parse_decoded(&raw_lyric)?;
        let timed = parsed.format != LyricFormat::Plain;
        let offset_ms = extract_offset_ms(&raw_lyric, parsed.offset_ms);

        let mut lines: Vec<LyricEntry> = parsed
            .lines
            .into_iter()
            .filter_map(|line| {
                let text = line.text.trim().to_owned();
                if text.is_empty() || (timed && text == "//") {
                    return None;
                }
                let start_ms = if timed {
                    line.start_ms.map(|ms| apply_offset(ms, offset_ms))
                } else {
                    None
                };
                Some(LyricEntry {
                    start_ms,
                    text,
                    translation: None,
                })
            })
            .collect();

        if lines.is_empty() {
            return None;
        }

        if timed {
            lines.sort_by_key(|entry| entry.start_ms.unwrap_or(u64::MAX));
        }

        let mut has_translation = false;
        if timed
            && let Some(raw_trans) = decode_lyric_text(&resp.trans)
            && let Some(parsed_trans) = parse_decoded(&raw_trans)
            && parsed_trans.format != LyricFormat::Plain
        {
            // 原文和译文可能有不同的时间偏移，分别校正后再按最近时间匹配，允许译文缺行。
            let trans_offset = extract_offset_ms(&raw_trans, parsed_trans.offset_ms);
            let mut trans_lines: Vec<(u64, String)> = parsed_trans
                .lines
                .into_iter()
                .filter_map(|line| {
                    let start_ms = line.start_ms?;
                    let text = line.text.trim();
                    if text.is_empty() || text == "//" {
                        return None;
                    }
                    Some((apply_offset(start_ms, trans_offset), text.to_owned()))
                })
                .collect();
            trans_lines.sort_by_key(|(ms, _)| *ms);

            if !trans_lines.is_empty() {
                for entry in &mut lines {
                    if let Some(orig_ms) = entry.start_ms
                        && let Some(matched) = nearest_translation(&trans_lines, orig_ms)
                    {
                        entry.translation = Some(matched);
                        has_translation = true;
                    }
                }
            }
        }

        let plain_text = lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");

        Some(Self {
            timed,
            has_translation,
            lines,
            plain_text,
        })
    }

    pub fn from_local_text(raw: &str) -> Option<Self> {
        let cleaned = raw.strip_prefix('\u{feff}').unwrap_or(raw);
        let parsed = parse_playback_lrc(cleaned)?;
        let timed = parsed.format != LyricFormat::Plain;
        let offset_ms = extract_offset_ms(cleaned, parsed.offset_ms);

        let mut lines: Vec<LyricEntry> = parsed
            .lines
            .into_iter()
            .filter_map(|line| {
                let text = line.text.trim().to_owned();
                if text.is_empty() || (timed && text == "//") {
                    return None;
                }
                let start_ms = if timed {
                    line.start_ms.map(|ms| apply_offset(ms, offset_ms))
                } else {
                    None
                };
                Some(LyricEntry {
                    start_ms,
                    text,
                    translation: None,
                })
            })
            .collect();

        if lines.is_empty() {
            return None;
        }

        let mut has_translation = false;
        if timed {
            lines.sort_by_key(|entry| entry.start_ms.unwrap_or(u64::MAX));
            let mut merged: Vec<LyricEntry> = Vec::with_capacity(lines.len());
            for entry in lines {
                if let Some(prev) = merged.last_mut()
                    && prev.start_ms.is_some()
                    && prev.start_ms == entry.start_ms
                    && prev.translation.is_none()
                    && prev.text != entry.text
                    && entry.text != "//"
                {
                    prev.translation = Some(entry.text);
                    has_translation = true;
                } else {
                    merged.push(entry);
                }
            }
            lines = merged;
        }

        let plain_text = lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");

        Some(Self {
            timed,
            has_translation,
            lines,
            plain_text,
        })
    }

    pub fn decode_local_bytes(bytes: &[u8]) -> Option<String> {
        if bytes.is_empty() {
            return None;
        }
        if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
            return Some(String::from_utf8_lossy(rest).into_owned());
        }
        if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
            return Some(decode_utf16_bytes(rest, u16::from_le_bytes));
        }
        if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
            return Some(decode_utf16_bytes(rest, u16::from_be_bytes));
        }
        Some(match std::str::from_utf8(bytes) {
            Ok(text) => text.to_owned(),
            Err(_) => String::from_utf8_lossy(bytes).into_owned(),
        })
    }

    pub fn active_index(&self, position_ms: u64) -> Option<usize> {
        if !self.timed || self.lines.is_empty() {
            return None;
        }
        self.lines
            .partition_point(|line| line.start_ms.unwrap_or(u64::MAX) <= position_ms)
            .checked_sub(1)
    }

    pub fn active_line_text(&self, index: Option<usize>) -> Option<String> {
        let line = self.lines.get(index?)?;
        let normalized = line.text.split_whitespace().collect::<Vec<_>>().join(" ");
        (!normalized.is_empty()).then_some(normalized)
    }
}

fn decode_utf16_bytes(bytes: &[u8], convert: fn([u8; 2]) -> u16) -> String {
    let (chunks, _) = bytes.as_chunks::<2>();
    let units: Vec<u16> = chunks.iter().copied().map(convert).collect();
    String::from_utf16_lossy(&units)
}

fn parse_decoded(raw: &str) -> Option<ParsedLyric> {
    parse_playback_qrc(raw).or_else(|| parse_playback_lrc(raw))
}

fn extract_offset_ms(raw: &str, parsed_offset: i64) -> i64 {
    if parsed_offset != 0 {
        return parsed_offset;
    }
    const TAG: &str = "[offset:";
    raw.lines()
        .find_map(|line| {
            let lower = line.to_ascii_lowercase();
            let start = lower.find(TAG)? + TAG.len();
            let rest = line.get(start..)?;
            let end = rest.find(']')?;
            rest[..end].trim().parse::<i64>().ok()
        })
        .unwrap_or(0)
}

fn apply_offset(start_ms: u64, offset_ms: i64) -> u64 {
    let adjusted = i128::from(start_ms) - i128::from(offset_ms);
    adjusted.max(0).min(i128::from(u64::MAX)) as u64
}

fn nearest_translation(trans_lines: &[(u64, String)], target_ms: u64) -> Option<String> {
    let idx = trans_lines.partition_point(|(ms, _)| *ms < target_ms);
    let mut best: Option<(u64, &str)> = None;
    for candidate in [idx.checked_sub(1), Some(idx)].into_iter().flatten() {
        if let Some((ms, text)) = trans_lines.get(candidate) {
            let diff = ms.abs_diff(target_ms);
            if diff <= TRANSLATION_MATCH_TOLERANCE_MS
                && best.is_none_or(|(best_diff, _)| diff < best_diff)
            {
                best = Some((diff, text.as_str()));
            }
        }
    }
    best.map(|(_, text)| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lrc_with_offset_and_aligned_translation() {
        let resp = GetLyricResponse {
            lyric: "[offset:500]\n[00:01.00]First line\n[00:05.00]Second line\n[00:10.00]Instrumental\n".into(),
            trans: "[00:00.60]第一行\n[00:04.40]第二行\n[00:09.50]//\n".into(),
            ..Default::default()
        };

        let parsed = TrackLyrics::from_response(&resp).expect("parsed lyrics");
        assert!(parsed.timed);
        assert!(parsed.has_translation);
        assert_eq!(parsed.lines.len(), 3);

        assert_eq!(parsed.lines[0].start_ms, Some(500));
        assert_eq!(parsed.lines[0].text, "First line");
        assert_eq!(parsed.lines[0].translation.as_deref(), Some("第一行"));

        assert_eq!(parsed.lines[1].start_ms, Some(4500));
        assert_eq!(parsed.lines[1].text, "Second line");
        assert_eq!(parsed.lines[1].translation.as_deref(), Some("第二行"));

        assert_eq!(parsed.lines[2].start_ms, Some(9500));
        assert_eq!(parsed.lines[2].text, "Instrumental");
        assert_eq!(parsed.lines[2].translation, None);
        assert_eq!(parsed.plain_text, "First line\nSecond line\nInstrumental");
    }

    #[test]
    fn parses_qrc_xml_and_base64_payloads() {
        let qrc_xml = r#"<QrcInfos><LyricInfo><LyricContent>[offset:0]
[1000,2000]Hello(1000,500) world(1500,500)
[4000,1500]Again(4000,1500)
</LyricContent></LyricInfo></QrcInfos>"#;
        let trans_lrc = "[00:01.05]你好世界\n[00:04.00]再次";

        let encoded_lyric = gtk::glib::base64_encode(qrc_xml.as_bytes()).to_string();
        let encoded_trans = gtk::glib::base64_encode(trans_lrc.as_bytes()).to_string();
        let resp = GetLyricResponse {
            lyric: encoded_lyric,
            trans: encoded_trans,
            ..Default::default()
        };

        let parsed = TrackLyrics::from_response(&resp).expect("parsed qrc");
        assert!(parsed.timed);
        assert!(parsed.has_translation);
        assert_eq!(parsed.lines.len(), 2);
        assert_eq!(parsed.lines[0].start_ms, Some(1000));
        assert_eq!(parsed.lines[0].text, "Hello world");
        assert_eq!(parsed.lines[0].translation.as_deref(), Some("你好世界"));
        assert_eq!(parsed.lines[1].start_ms, Some(4000));
        assert_eq!(parsed.lines[1].text, "Again");
    }

    #[test]
    fn handles_plain_untimed_lyrics_and_active_lookup() {
        let plain = GetLyricResponse {
            lyric: "Line one\nLine two\n".into(),
            trans: "[00:01.00]Ignored\n".into(),
            ..Default::default()
        };
        let parsed_plain = TrackLyrics::from_response(&plain).expect("plain lyrics");
        assert!(!parsed_plain.timed);
        assert!(!parsed_plain.has_translation);
        assert_eq!(parsed_plain.active_index(1000), None);
        assert_eq!(parsed_plain.lines[0].start_ms, None);

        let timed = TrackLyrics::from_response(&GetLyricResponse {
            lyric: "[00:02.00]First\n[00:05.00]Line\n  break\n[00:10.00]Third\n".into(),
            ..Default::default()
        })
        .expect("timed lyrics");
        assert_eq!(timed.active_index(1999), None);
        assert_eq!(timed.active_index(2000), Some(0));
        assert_eq!(timed.active_index(4999), Some(0));
        assert_eq!(timed.active_index(5000), Some(1));
        assert_eq!(timed.active_index(20000), Some(2));
        assert_eq!(timed.active_line_text(Some(0)).as_deref(), Some("First"));
        assert_eq!(timed.active_line_text(None), None);

        let multiline = TrackLyrics {
            timed: true,
            has_translation: false,
            lines: vec![LyricEntry {
                start_ms: Some(0),
                text: "Hello\n   world  ".into(),
                translation: None,
            }],
            plain_text: "Hello\n   world  ".into(),
        };
        assert_eq!(
            multiline.active_line_text(Some(0)).as_deref(),
            Some("Hello world")
        );
    }

    #[test]
    fn parses_local_lrc_bilingual_plain_and_bom_encodings() {
        let lrc = "\u{feff}[offset:250]\n[00:01.00]Hello\n[00:01.00]你好\n[00:05.00]World\n";
        let parsed = TrackLyrics::from_local_text(lrc).expect("parsed local lrc");
        assert!(parsed.timed);
        assert!(parsed.has_translation);
        assert_eq!(parsed.lines.len(), 2);
        assert_eq!(parsed.lines[0].start_ms, Some(750));
        assert_eq!(parsed.lines[0].text, "Hello");
        assert_eq!(parsed.lines[0].translation.as_deref(), Some("你好"));
        assert_eq!(parsed.lines[1].start_ms, Some(4750));
        assert_eq!(parsed.lines[1].text, "World");
        assert_eq!(parsed.lines[1].translation, None);

        let plain = TrackLyrics::from_local_text("First line\nSecond line\n").expect("plain");
        assert!(!plain.timed);
        assert!(!plain.has_translation);
        assert_eq!(plain.lines.len(), 2);

        let mut utf16le = vec![0xFF, 0xFE];
        for unit in "[00:01.00]测试".encode_utf16() {
            utf16le.extend_from_slice(&unit.to_le_bytes());
        }
        let decoded_le = TrackLyrics::decode_local_bytes(&utf16le).expect("utf16le");
        assert_eq!(decoded_le, "[00:01.00]测试");

        let mut utf16be = vec![0xFE, 0xFF];
        for unit in "[00:02.00]Test".encode_utf16() {
            utf16be.extend_from_slice(&unit.to_be_bytes());
        }
        let decoded_be = TrackLyrics::decode_local_bytes(&utf16be).expect("utf16be");
        assert_eq!(decoded_be, "[00:02.00]Test");

        let utf8_bom = b"\xEF\xBB\xBF[00:03.00]Line";
        assert_eq!(
            TrackLyrics::decode_local_bytes(utf8_bom).as_deref(),
            Some("[00:03.00]Line")
        );
    }

    #[test]
    fn skips_local_bilingual_placeholder_and_parses_mixed_or_inline_offset() {
        let lrc = "[00:01.00]Hello\n[00:01.00]//\n[00:05.00]World\n";
        let parsed = TrackLyrics::from_local_text(lrc).expect("parsed bilingual local lrc");
        assert!(!parsed.has_translation);
        assert_eq!(parsed.lines.len(), 2);
        assert_eq!(parsed.active_index(1000), Some(0));
        assert_eq!(parsed.active_line_text(Some(0)).as_deref(), Some("Hello"));

        let mixed = TrackLyrics::from_local_text("[Offset:500]\n[00:01.00]Hello\n").unwrap();
        assert_eq!(mixed.lines[0].start_ms, Some(500));

        let qrc_xml = "<QrcInfos><LyricInfo><LyricContent>[offset:500]\n[1000,2000]Hello(1000,500)\n</LyricContent></LyricInfo></QrcInfos>";
        let resp = GetLyricResponse {
            lyric: gtk::glib::base64_encode(qrc_xml.as_bytes()).to_string(),
            ..Default::default()
        };
        let qrc = TrackLyrics::from_response(&resp).expect("parsed qrc with inline offset");
        assert_eq!(qrc.lines[0].start_ms, Some(500));
    }
}
