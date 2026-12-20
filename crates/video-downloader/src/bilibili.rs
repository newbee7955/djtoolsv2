use crate::sanitize::sanitize_filename;
use anyhow::{bail, ensure, Context, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::OnceLock;
use url::Url;

pub const DEFAULT_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/128.0.0.0 Safari/537.36";
pub const REFERER: &str = "https://www.bilibili.com/";

pub const BILI_QUALITY_OPTIONS: [(u32, &str); 5] = [
    (116, "1080P 60帧 高清"),
    (80, "1080P 高清"),
    (64, "720P 高清"),
    (32, "480P 清晰"),
    (16, "360P 流畅"),
];

pub fn quality_label(qn: u32) -> String {
    for (id, label) in BILI_QUALITY_OPTIONS {
        if id == qn {
            return label.to_string();
        }
    }
    match qn {
        120 => "4K 超清".to_string(),
        112 => "1080P+ 高码率".to_string(),
        _ => format!("{qn}P"),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BiliId {
    Bvid(String),
    Aid(String),
    ShortUrl(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BiliOwner {
    pub mid: u64,
    pub name: String,
    pub face: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BiliPage {
    pub cid: u64,
    pub page: u32,
    pub part: String,
    pub duration: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BiliVideoInfo {
    pub bvid: String,
    pub aid: u64,
    pub title: String,
    pub desc: String,
    pub pic: String,
    pub duration: u64,
    pub owner: BiliOwner,
    pub pages: Vec<BiliPage>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BiliPlayStream {
    pub quality: u32,
    pub accept_qualities: Vec<u32>,
    pub video_urls: Vec<String>,
    pub audio_urls: Vec<String>,
}

pub fn extract_bili_id(input: &str) -> Option<BiliId> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    static SHORT_RE: OnceLock<Regex> = OnceLock::new();
    static BV_RE: OnceLock<Regex> = OnceLock::new();
    static AV_RE: OnceLock<Regex> = OnceLock::new();

    let short_re = SHORT_RE.get_or_init(|| {
        Regex::new(r"(?i)(https?://(?:b23\.tv|bili2233\.cn)/[a-zA-Z0-9]+)").unwrap()
    });
    if let Some(m) = short_re.captures(trimmed).and_then(|c| c.get(1)) {
        return Some(BiliId::ShortUrl(m.as_str().to_string()));
    }
    let bv_re = BV_RE.get_or_init(|| Regex::new(r"(?i)(BV[a-zA-Z0-9]{10})").unwrap());
    if let Some(m) = bv_re.captures(trimmed).and_then(|c| c.get(1)) {
        return Some(BiliId::Bvid(m.as_str().to_string()));
    }
    let av_re = AV_RE.get_or_init(|| Regex::new(r"(?i)\bav(\d+)\b").unwrap());
    if let Some(m) = av_re.captures(trimmed).and_then(|c| c.get(1)) {
        return Some(BiliId::Aid(m.as_str().to_string()));
    }
    None
}

pub fn extract_bvid_from_redirect(location: Option<&str>, html: &str) -> Option<String> {
    static BV_RE: OnceLock<Regex> = OnceLock::new();
    let bv_re = BV_RE.get_or_init(|| Regex::new(r"(?i)(BV[a-zA-Z0-9]{10})").unwrap());
    if let Some(loc) = location {
        if let Some(m) = bv_re.captures(loc).and_then(|c| c.get(1)) {
            return Some(m.as_str().to_string());
        }
    }
    bv_re
        .captures(html)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
}

pub fn parse_view_json(json: &Value) -> Result<BiliVideoInfo> {
    let code = json.get("code").and_then(Value::as_i64).unwrap_or(-1);
    let data = json.get("data").filter(|v| !v.is_null());
    if code != 0 || data.is_none() {
        let msg = json
            .get("message")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("获取视频信息失败，可能触发风控或视频已下架");
        bail!("{msg}");
    }
    let data = data.unwrap();
    let bvid = data
        .get("bvid")
        .and_then(Value::as_str)
        .context("视频响应缺少 BV 号")?
        .to_string();
    let aid = data.get("aid").and_then(Value::as_u64).unwrap_or(0);
    let title = data
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("B站视频")
        .to_string();
    let desc = data
        .get("desc")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let pic = data
        .get("pic")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let duration = data.get("duration").and_then(Value::as_u64).unwrap_or(0);
    let owner_obj = data.get("owner");
    let owner = BiliOwner {
        mid: owner_obj
            .and_then(|o| o.get("mid"))
            .and_then(Value::as_u64)
            .unwrap_or(0),
        name: owner_obj
            .and_then(|o| o.get("name"))
            .and_then(Value::as_str)
            .unwrap_or("UP主")
            .to_string(),
        face: owner_obj
            .and_then(|o| o.get("face"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    };
    let pages_arr = data
        .get("pages")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut pages = Vec::with_capacity(pages_arr.len());
    for (idx, p) in pages_arr.iter().enumerate() {
        let page_num = p
            .get("page")
            .and_then(Value::as_u64)
            .unwrap_or((idx + 1) as u64) as u32;
        let cid = p.get("cid").and_then(Value::as_u64).unwrap_or(0);
        let part = p
            .get("part")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("第 {page_num} 集"));
        let p_dur = p.get("duration").and_then(Value::as_u64).unwrap_or(0);
        pages.push(BiliPage {
            cid,
            page: page_num,
            part,
            duration: p_dur,
        });
    }
    ensure!(!pages.is_empty(), "该视频未包含可下载的分集");
    Ok(BiliVideoInfo {
        bvid,
        aid,
        title,
        desc,
        pic,
        duration,
        owner,
        pages,
    })
}

fn score_cdn_url(raw: &str) -> i32 {
    let Ok(parsed) = Url::parse(raw) else {
        return -1;
    };
    let Some(host) = parsed.host_str() else {
        return -1;
    };
    let host = host.to_ascii_lowercase();
    let standard_port = match (parsed.scheme(), parsed.port()) {
        ("https", None | Some(443)) => true,
        ("http", None | Some(80)) => true,
        _ => false,
    };
    if parsed.scheme() == "https" && host.ends_with(".bilivideo.com") && standard_port {
        100
    } else if parsed.scheme() == "https" && host.ends_with(".bilivideo.cn") && standard_port {
        80
    } else if parsed.scheme() == "https" && standard_port {
        60
    } else if parsed.scheme() == "https" {
        10
    } else if parsed.scheme() == "http" && host.ends_with(".bilivideo.com") && standard_port {
        5
    } else {
        0
    }
}

pub fn pick_playable_urls(candidates: &[String]) -> Vec<String> {
    let mut scored: Vec<(i32, usize, String)> = candidates
        .iter()
        .enumerate()
        .filter_map(|(idx, u)| {
            let trimmed = u.trim();
            if trimmed.is_empty() {
                return None;
            }
            let s = score_cdn_url(trimmed);
            (s >= 0).then_some((s, idx, trimmed.to_string()))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let mut out = Vec::new();
    for (_, _, u) in scored {
        if !out.contains(&u) {
            out.push(u);
        }
    }
    out
}

fn collect_dash_urls(item: &Value) -> Vec<String> {
    let mut candidates = Vec::new();
    for key in ["baseUrl", "base_url"] {
        if let Some(u) = item.get(key).and_then(Value::as_str) {
            candidates.push(u.to_string());
        }
    }
    for key in ["backupUrl", "backup_url"] {
        if let Some(arr) = item.get(key).and_then(Value::as_array) {
            for u in arr.iter().filter_map(Value::as_str) {
                candidates.push(u.to_string());
            }
        }
    }
    pick_playable_urls(&candidates)
}

pub fn parse_playurl_json(
    json: &Value,
    requested_qn: u32,
    prefer_dash: bool,
) -> Result<BiliPlayStream> {
    let code = json.get("code").and_then(Value::as_i64).unwrap_or(-1);
    let data = json.get("data").filter(|v| !v.is_null());
    if code != 0 || data.is_none() {
        let msg = json
            .get("message")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("获取视频流地址失败");
        bail!("{msg}");
    }
    let data = data.unwrap();
    let accept_qualities: Vec<u32> = data
        .get("accept_quality")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_u64)
                .map(|n| n as u32)
                .collect()
        })
        .unwrap_or_default();

    if prefer_dash {
        if let Some(dash) = data.get("dash").filter(|v| !v.is_null()) {
            let videos = dash
                .get("video")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            if !videos.is_empty() {
                let picked_video = videos
                    .iter()
                    .find(|v| v.get("id").and_then(Value::as_u64) == Some(requested_qn as u64))
                    .or_else(|| {
                        videos
                            .iter()
                            .filter(|v| {
                                v.get("id")
                                    .and_then(Value::as_u64)
                                    .is_some_and(|id| id <= requested_qn as u64)
                            })
                            .max_by_key(|v| v.get("id").and_then(Value::as_u64).unwrap_or(0))
                    })
                    .unwrap_or(&videos[0]);
                let video_urls = collect_dash_urls(picked_video);
                let audio_urls = dash
                    .get("audio")
                    .and_then(Value::as_array)
                    .and_then(|arr| arr.first())
                    .map(collect_dash_urls)
                    .unwrap_or_default();
                if !video_urls.is_empty() {
                    let quality = picked_video
                        .get("id")
                        .and_then(Value::as_u64)
                        .map(|n| n as u32)
                        .unwrap_or_else(|| {
                            data.get("quality")
                                .and_then(Value::as_u64)
                                .unwrap_or(requested_qn as u64) as u32
                        });
                    return Ok(BiliPlayStream {
                        quality,
                        accept_qualities,
                        video_urls,
                        audio_urls,
                    });
                }
            }
        }
    }

    if let Some(durl) = data.get("durl").and_then(Value::as_array) {
        let mut candidates = Vec::new();
        for seg in durl {
            if let Some(u) = seg.get("url").and_then(Value::as_str) {
                candidates.push(u.to_string());
            }
            if let Some(backups) = seg.get("backup_url").and_then(Value::as_array) {
                for u in backups.iter().filter_map(Value::as_str) {
                    candidates.push(u.to_string());
                }
            }
        }
        let video_urls = pick_playable_urls(&candidates);
        if !video_urls.is_empty() {
            let quality = data
                .get("quality")
                .and_then(Value::as_u64)
                .unwrap_or(requested_qn as u64) as u32;
            return Ok(BiliPlayStream {
                quality,
                accept_qualities,
                video_urls,
                audio_urls: Vec::new(),
            });
        }
    }

    bail!("未解析到可播放的 B 站视频流地址")
}

pub fn format_bili_filename(
    video_title: &str,
    page: &BiliPage,
    multi_selected: bool,
    quality_label_str: &str,
) -> String {
    let raw = if multi_selected {
        format!(
            "{video_title} - P{} {} [{quality_label_str}]",
            page.page, page.part
        )
    } else {
        format!("{video_title} [{quality_label_str}]")
    };
    format!("{}.mp4", sanitize_filename(&raw))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn extract_bili_ids_bv_av_short() {
        assert_eq!(
            extract_bili_id("https://www.bilibili.com/video/BV1xx411c7mD"),
            Some(BiliId::Bvid("BV1xx411c7mD".into()))
        );
        assert_eq!(
            extract_bili_id("av170001"),
            Some(BiliId::Aid("170001".into()))
        );
        assert_eq!(
            extract_bili_id("https://b23.tv/abc123"),
            Some(BiliId::ShortUrl("https://b23.tv/abc123".into()))
        );
        assert_eq!(extract_bili_id("随便一段文字"), None);
    }

    #[test]
    fn cdn_url_scoring_prefers_bilivideo_com_https() {
        let picked = pick_playable_urls(&[
            "https://xy1.bilivideo.cn/a.m4s".into(),
            "http://upos.bilivideo.com/a.m4s".into(),
            "https://upos.bilivideo.com:8082/a.m4s".into(),
            "https://upos.bilivideo.com/a.m4s".into(),
        ]);
        assert_eq!(picked[0], "https://upos.bilivideo.com/a.m4s");
        assert_eq!(picked[1], "https://xy1.bilivideo.cn/a.m4s");
    }

    #[test]
    fn parse_view_and_dash_vs_durl() {
        let view = json!({
            "code": 0,
            "data": {
                "bvid": "BV1xx411c7mD",
                "aid": 170001,
                "title": "B站测试",
                "desc": "简介",
                "pic": "https://i0.hdslb.com/1.jpg",
                "duration": 180,
                "owner": { "mid": 1, "name": "UP甲", "face": "" },
                "pages": [
                    { "cid": 11, "page": 1, "part": "上集", "duration": 90 },
                    { "cid": 12, "page": 2, "part": "下集", "duration": 90 }
                ]
            }
        });
        let info = parse_view_json(&view).unwrap();
        assert_eq!(info.pages.len(), 2);

        let play_dash = json!({
            "code": 0,
            "data": {
                "quality": 80,
                "accept_quality": [116, 80, 64, 32, 16],
                "dash": {
                    "video": [
                        { "id": 64, "baseUrl": "https://upos.bilivideo.com/720.m4s" },
                        { "id": 80, "baseUrl": "https://xy.bilivideo.cn/1080.m4s", "backupUrl": ["https://upos.bilivideo.com/1080.m4s"] }
                    ],
                    "audio": [
                        { "id": 30280, "baseUrl": "https://upos.bilivideo.com/audio.m4s" }
                    ]
                }
            }
        });
        let dash_stream = parse_playurl_json(&play_dash, 80, true).unwrap();
        assert_eq!(dash_stream.quality, 80);
        assert_eq!(
            dash_stream.video_urls[0],
            "https://upos.bilivideo.com/1080.m4s"
        );
        assert_eq!(
            dash_stream.audio_urls[0],
            "https://upos.bilivideo.com/audio.m4s"
        );

        let play_durl = json!({
            "code": 0,
            "data": {
                "quality": 64,
                "durl": [{ "url": "https://upos.bilivideo.com/720.mp4" }]
            }
        });
        let durl_stream = parse_playurl_json(&play_durl, 80, false).unwrap();
        assert_eq!(durl_stream.quality, 64);
        assert!(durl_stream.audio_urls.is_empty());
        assert_eq!(
            format_bili_filename(&info.title, &info.pages[0], true, "720P 高清"),
            "B站测试 - P1 上集 [720P 高清].mp4"
        );
    }
}
