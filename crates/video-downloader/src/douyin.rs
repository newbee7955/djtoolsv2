use anyhow::{bail, ensure, Context, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::sync::OnceLock;

pub const MOBILE_UA: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 16_6 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/16.6 Mobile/15E148 Safari/604.1";
pub const DESKTOP_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/128.0.0.0 Safari/537.36";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QualityOption {
    pub label: String,
    pub url: String,
    pub bit_rate: u64,
    pub quality_type: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DouyinVideoItem {
    pub aweme_id: String,
    pub title: String,
    pub cover: String,
    pub video_url: String,
    pub duration: u64,
    pub author_name: String,
    pub author_avatar: String,
    pub author_sec_uid: String,
    pub ratio: String,
    pub qualities: Vec<QualityOption>,
    pub selected_quality_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DouyinUserItem {
    pub sec_uid: String,
    pub uid: String,
    pub nickname: String,
    pub avatar: String,
    pub unique_id: String,
    pub signature: String,
    pub follower_count: u64,
    pub total_favorited: u64,
    pub aweme_count: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DouyinResultKind {
    Video,
    Mix,
    Zhuanti,
    User,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DouyinParseResult {
    pub kind: DouyinResultKind,
    pub title: String,
    pub items: Vec<DouyinVideoItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DouyinUserPostsPage {
    pub videos: Vec<DouyinVideoItem>,
    pub has_more: bool,
    pub max_cursor: i64,
    pub user: Option<DouyinUserItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DouyinInput {
    Zhuanti {
        id: String,
        raw_url: String,
    },
    Mix {
        id: String,
        raw_url: String,
    },
    Video {
        aweme_id: String,
        mix_id: Option<String>,
        raw_url: String,
    },
    User {
        sec_uid: String,
        raw_url: String,
    },
}

#[derive(Debug, Clone)]
pub enum DouyinApiError {
    AuthRequired(String),
    Message(String),
}

impl std::fmt::Display for DouyinApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AuthRequired(msg) | Self::Message(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for DouyinApiError {}

pub fn extract_url_from_text(text: &str) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re =
        RE.get_or_init(|| Regex::new(r"https?://[a-zA-Z0-9\-._~:/?#\[\]@!$&'()*+,;=%]+").unwrap());
    re.find(text)
        .map(|m| m.as_str().to_string())
        .unwrap_or_else(|| text.trim().to_string())
}

pub fn needs_redirect_resolution(url: &str) -> bool {
    url.contains("v.douyin.com") || url.contains("b.douyin.com") || url.contains("iesdouyin.com")
}

pub fn extract_redirect_target(location: Option<&str>, html: &str) -> Option<String> {
    if let Some(loc) = location.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(loc.to_string());
    }
    static CANONICAL: OnceLock<Regex> = OnceLock::new();
    let canonical = CANONICAL.get_or_init(|| {
        Regex::new(r#"<link[^>]*rel=["']canonical["'][^>]*href=["']([^"']+)["']"#).unwrap()
    });
    if let Some(cap) = canonical.captures(html) {
        if let Some(m) = cap.get(1) {
            return Some(m.as_str().to_string());
        }
    }
    static VIDEO_ID: OnceLock<Regex> = OnceLock::new();
    let video_id = VIDEO_ID.get_or_init(|| Regex::new(r"/video/(\d{15,21})").unwrap());
    video_id
        .captures(html)
        .and_then(|c| c.get(1))
        .map(|m| format!("https://www.douyin.com/video/{}", m.as_str()))
}

pub fn extract_zhuanti_id(text: &str) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"/zhuanti/(\d{15,21})").unwrap());
    re.captures(text)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
}

pub fn extract_mix_id(text: &str) -> Option<String> {
    static RES: OnceLock<[Regex; 5]> = OnceLock::new();
    let res = RES.get_or_init(|| {
        [
            Regex::new(r"/collection/(\d{15,21})").unwrap(),
            Regex::new(r"/series/(\d{15,21})").unwrap(),
            Regex::new(r"mix_id=(\d{15,21})").unwrap(),
            Regex::new(r"series_id=(\d{15,21})").unwrap(),
            Regex::new(r"/mix/detail/(\d{15,21})").unwrap(),
        ]
    });
    res.iter()
        .find_map(|re| re.captures(text).and_then(|c| c.get(1)))
        .map(|m| m.as_str().to_string())
}

pub fn extract_aweme_id(text: &str) -> Option<String> {
    let trimmed = text.trim();
    static PURE: OnceLock<Regex> = OnceLock::new();
    let pure = PURE.get_or_init(|| Regex::new(r"^\d{15,21}$").unwrap());
    if pure.is_match(trimmed) {
        return Some(trimmed.to_string());
    }
    static RES: OnceLock<[Regex; 4]> = OnceLock::new();
    let res = RES.get_or_init(|| {
        [
            Regex::new(r"/video/(\d{15,21})").unwrap(),
            Regex::new(r"/note/(\d{15,21})").unwrap(),
            Regex::new(r"modal_id=(\d{15,21})").unwrap(),
            Regex::new(r"item_ids?=(\d{15,21})").unwrap(),
        ]
    });
    res.iter()
        .find_map(|re| re.captures(trimmed).and_then(|c| c.get(1)))
        .map(|m| m.as_str().to_string())
}

pub fn extract_sec_uid(text: &str) -> Option<String> {
    let trimmed = text.trim();
    static RES: OnceLock<[Regex; 3]> = OnceLock::new();
    let res = RES.get_or_init(|| {
        [
            Regex::new(r"/user/([a-zA-Z0-9_\-]+)").unwrap(),
            Regex::new(r"sec_user_id=([a-zA-Z0-9_\-]+)").unwrap(),
            Regex::new(r"sec_uid=([a-zA-Z0-9_\-]+)").unwrap(),
        ]
    });
    if let Some(m) = res
        .iter()
        .find_map(|re| re.captures(trimmed).and_then(|c| c.get(1)))
    {
        return Some(m.as_str().to_string());
    }
    if trimmed.starts_with("MS4wLj") {
        let token = trimmed.split(['?', '#', '&', ' ']).next().unwrap_or("");
        if !token.is_empty() {
            return Some(token.to_string());
        }
    }
    None
}

pub fn classify_input(raw_input: &str, resolved_url: &str) -> Result<DouyinInput> {
    let trimmed = raw_input.trim();
    ensure!(!trimmed.is_empty(), "请输入有效的抖音链接或作品 ID");
    let target = if resolved_url.trim().is_empty() {
        trimmed
    } else {
        resolved_url.trim()
    };

    if let Some(id) = extract_zhuanti_id(target) {
        return Ok(DouyinInput::Zhuanti {
            id,
            raw_url: target.to_string(),
        });
    }
    let mix_id = extract_mix_id(target);
    if let Some(ref id) = mix_id {
        if target.contains("/collection/")
            || target.contains("/series/")
            || target.contains("/mix/detail")
            || trimmed.contains("合集")
        {
            return Ok(DouyinInput::Mix {
                id: id.clone(),
                raw_url: target.to_string(),
            });
        }
    }
    if let Some(aweme_id) = extract_aweme_id(target) {
        return Ok(DouyinInput::Video {
            aweme_id,
            mix_id,
            raw_url: target.to_string(),
        });
    }
    if let Some(id) = mix_id {
        return Ok(DouyinInput::Mix {
            id,
            raw_url: target.to_string(),
        });
    }
    if let Some(sec_uid) = extract_sec_uid(target) {
        return Ok(DouyinInput::User {
            sec_uid,
            raw_url: target.to_string(),
        });
    }
    bail!("未能识别该抖音链接，请确认输入了单作品、合集、专题或创作者主页链接")
}

pub fn parse_ttwid_from_set_cookie<'a>(
    headers: impl IntoIterator<Item = &'a str>,
) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"ttwid=([^;\s]+)").unwrap());
    for h in headers {
        if let Some(cap) = re.captures(h) {
            if let Some(val) = cap.get(1) {
                return Some(val.as_str().to_string());
            }
        }
    }
    None
}

fn first_str(v: Option<&Value>) -> String {
    v.and_then(Value::as_str).unwrap_or("").to_string()
}

fn first_url(v: Option<&Value>) -> String {
    v.and_then(|x| x.get("url_list"))
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn pick_play_url(play_addr: Option<&Value>) -> String {
    let Some(list) = play_addr
        .and_then(|x| x.get("url_list"))
        .and_then(Value::as_array)
    else {
        return String::new();
    };
    list.iter()
        .filter_map(Value::as_str)
        .find(|u| u.contains("aweme/v1/play"))
        .or_else(|| list.first().and_then(Value::as_str))
        .unwrap_or("")
        .to_string()
}

fn gear_resolution(gear_name: &str, height: u64, quality_type: u32) -> (String, u32) {
    static DIGITS: OnceLock<Regex> = OnceLock::new();
    let digits = DIGITS.get_or_init(|| Regex::new(r"(2160|1440|1080|720|540|480|360)").unwrap());
    let res = digits
        .captures(gear_name)
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().parse::<u32>().ok())
        .filter(|&v| v > 0)
        .or_else(|| (height >= 360).then_some(height as u32))
        .unwrap_or(quality_type);

    let label = match res {
        r if r >= 2160 => "4K 超清".to_string(),
        r if r >= 1080 => "1080P 超清".to_string(),
        r if r >= 720 => "720P 高清".to_string(),
        r if r >= 540 => "540P 标清".to_string(),
        r if r >= 360 => format!("{r}P"),
        _ if !gear_name.is_empty() => gear_name.to_string(),
        _ => "默认画质".to_string(),
    };
    (label, res)
}

pub fn parse_aweme_item(item: &Value) -> DouyinVideoItem {
    let aweme_id = item
        .get("aweme_id")
        .or_else(|| item.get("id"))
        .and_then(|v| {
            v.as_str()
                .map(str::to_string)
                .or_else(|| v.as_u64().map(|n| n.to_string()))
        })
        .unwrap_or_default();

    let raw_desc = item.get("desc").and_then(Value::as_str).unwrap_or("");
    let title = if raw_desc.trim().is_empty() {
        format!("抖音视频_{aweme_id}")
    } else {
        raw_desc
            .lines()
            .next()
            .unwrap_or("")
            .chars()
            .take(120)
            .collect::<String>()
    };

    let video = item.get("video");
    let cover = [
        video.and_then(|v| v.get("cover")),
        video.and_then(|v| v.get("origin_cover")),
        video.and_then(|v| v.get("dynamic_cover")),
    ]
    .into_iter()
    .map(first_url)
    .find(|s| !s.is_empty())
    .unwrap_or_default();

    let play_endpoint = pick_play_url(video.and_then(|v| v.get("play_addr")));

    let mut qualities: Vec<QualityOption> = Vec::new();
    if let Some(bit_rates) = video
        .and_then(|v| v.get("bit_rate"))
        .and_then(Value::as_array)
    {
        for br in bit_rates {
            let play_addr = br.get("play_addr");
            let q_url = pick_play_url(play_addr);
            if q_url.is_empty() {
                continue;
            }
            let gear_name = first_str(br.get("gear_name"));
            let q_type = br.get("quality_type").and_then(Value::as_u64).unwrap_or(0) as u32;
            let height = play_addr
                .and_then(|p| p.get("height"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let bit_rate = br.get("bit_rate").and_then(Value::as_u64).unwrap_or(0);
            let (base_label, rank) = gear_resolution(&gear_name, height, q_type);
            let mbps = if bit_rate > 0 {
                format!(" (~{:.1}Mbps)", bit_rate as f64 / 1_000_000.0)
            } else {
                String::new()
            };
            let label = format!("{base_label}{mbps}");
            if !qualities.iter().any(|q| q.url == q_url || q.label == label) {
                qualities.push(QualityOption {
                    label,
                    url: q_url,
                    bit_rate,
                    quality_type: rank,
                });
            }
        }
        qualities.sort_by(|a, b| (b.quality_type, b.bit_rate).cmp(&(a.quality_type, a.bit_rate)));
    }
    if qualities.is_empty() && !play_endpoint.is_empty() {
        qualities.push(QualityOption {
            label: "默认原画".to_string(),
            url: play_endpoint.clone(),
            bit_rate: 0,
            quality_type: 0,
        });
    }

    let duration_ms = video
        .and_then(|v| v.get("duration"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let duration = (duration_ms as f64 / 1000.0).round() as u64;

    let author = item.get("author");
    let author_name = author
        .and_then(|a| a.get("nickname"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("抖音创作者")
        .to_string();
    let author_avatar = first_url(author.and_then(|a| a.get("avatar_thumb")));
    let author_sec_uid = first_str(author.and_then(|a| a.get("sec_uid")));
    let ratio = video
        .and_then(|v| v.get("ratio"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("高清")
        .to_string();

    let default_url = qualities
        .first()
        .map(|q| q.url.clone())
        .filter(|u| !u.is_empty())
        .or_else(|| (!play_endpoint.is_empty()).then_some(play_endpoint.clone()))
        .unwrap_or_else(|| format!("https://www.douyin.com/video/{aweme_id}"));

    DouyinVideoItem {
        aweme_id,
        title,
        cover,
        video_url: default_url.clone(),
        duration,
        author_name,
        author_avatar,
        author_sec_uid,
        ratio,
        qualities,
        selected_quality_url: default_url,
    }
}

pub fn parse_video_detail_json(json: &Value) -> Result<DouyinVideoItem> {
    let detail = json
        .get("aweme_detail")
        .filter(|v| !v.is_null())
        .context("接口未返回作品详情")?;
    Ok(parse_aweme_item(detail))
}

fn unescape_douyin_url(raw: &str) -> String {
    raw.replace("\\u0026", "&").replace("\\/", "/")
}

pub fn parse_mobile_share_html(html: &str, aweme_id: &str) -> Result<DouyinVideoItem> {
    static TITLE_RE: OnceLock<Regex> = OnceLock::new();
    static PLAY_RE: OnceLock<Regex> = OnceLock::new();
    static COVER_RE: OnceLock<Regex> = OnceLock::new();

    let title_re = TITLE_RE.get_or_init(|| Regex::new(r"<title>([^<]+)</title>").unwrap());
    let play_re = PLAY_RE.get_or_init(|| {
        Regex::new(r#""play_addr":\{"uri":"[^"]*","url_list":\["([^"]+)""#).unwrap()
    });
    let cover_re = COVER_RE
        .get_or_init(|| Regex::new(r#""cover":\{"uri":"[^"]*","url_list":\["([^"]+)""#).unwrap());

    let title = title_re
        .captures(html)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().replace(" - 抖音", "").trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("抖音视频_{aweme_id}"));
    let play_url = play_re
        .captures(html)
        .and_then(|c| c.get(1))
        .map(|m| unescape_douyin_url(m.as_str()))
        .context("移动分享页未包含可播放地址")?;
    let cover = cover_re
        .captures(html)
        .and_then(|c| c.get(1))
        .map(|m| unescape_douyin_url(m.as_str()))
        .unwrap_or_default();

    Ok(DouyinVideoItem {
        aweme_id: aweme_id.to_string(),
        title,
        cover,
        video_url: play_url.clone(),
        duration: 0,
        author_name: "抖音创作者".to_string(),
        author_avatar: String::new(),
        author_sec_uid: String::new(),
        ratio: "高清".to_string(),
        qualities: vec![QualityOption {
            label: "默认原画".to_string(),
            url: play_url.clone(),
            bit_rate: 0,
            quality_type: 0,
        }],
        selected_quality_url: play_url,
    })
}

pub fn parse_collection_json(json: &Value, mix_id: &str) -> Result<DouyinParseResult> {
    let arr = json
        .get("aweme_list")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
        .context("合集接口未返回作品列表")?;
    let items: Vec<_> = arr.iter().map(parse_aweme_item).collect();
    Ok(DouyinParseResult {
        kind: DouyinResultKind::Mix,
        title: format!("合集_{mix_id}"),
        items,
    })
}

pub fn parse_collection_html(html: &str, mix_id: &str) -> Result<DouyinParseResult> {
    static TITLE_RE: OnceLock<Regex> = OnceLock::new();
    static VIDEO_RE: OnceLock<Regex> = OnceLock::new();
    let title_re = TITLE_RE.get_or_init(|| Regex::new(r"<title>([^<]+)</title>").unwrap());
    let video_re = VIDEO_RE.get_or_init(|| Regex::new(r"/video/(\d{15,21})").unwrap());

    let raw_title = title_re
        .captures(html)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().replace(" - 抖音", "").trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("合集_{mix_id}"));
    let (title, author) = if let Some((t, a)) = raw_title.split_once(" - ") {
        (t.to_string(), a.to_string())
    } else {
        (raw_title, "合集作者".to_string())
    };

    let mut seen = HashSet::new();
    let mut items = Vec::new();
    for cap in video_re.captures_iter(html) {
        let vid = cap[1].to_string();
        if !seen.insert(vid.clone()) {
            continue;
        }
        let page_url = format!("https://www.douyin.com/video/{vid}");
        items.push(DouyinVideoItem {
            aweme_id: vid.clone(),
            title: format!("合集视频_{vid}"),
            cover: String::new(),
            video_url: page_url.clone(),
            duration: 0,
            author_name: author.clone(),
            author_avatar: String::new(),
            author_sec_uid: String::new(),
            ratio: "高清".to_string(),
            qualities: Vec::new(),
            selected_quality_url: page_url,
        });
    }
    ensure!(
        !items.is_empty(),
        "未能解析合集内容，可能需要授权或合集已下架"
    );
    Ok(DouyinParseResult {
        kind: DouyinResultKind::Mix,
        title,
        items,
    })
}

pub fn parse_zhuanti_html(html: &str, zhuanti_id: &str) -> Result<DouyinParseResult> {
    static KW_RE: OnceLock<Regex> = OnceLock::new();
    static DESC_RE: OnceLock<Regex> = OnceLock::new();
    static ITEM_RE: OnceLock<Regex> = OnceLock::new();
    static VID_SHARE_RE: OnceLock<Regex> = OnceLock::new();
    static VID_PATH_RE: OnceLock<Regex> = OnceLock::new();
    static ITEM_TITLE_RE: OnceLock<Regex> = OnceLock::new();
    static ALT_RE: OnceLock<Regex> = OnceLock::new();
    static COVER_IMG_RE: OnceLock<Regex> = OnceLock::new();
    static COVER_BG_RE: OnceLock<Regex> = OnceLock::new();
    static CREATOR_RE: OnceLock<Regex> = OnceLock::new();
    static DUR_RE: OnceLock<Regex> = OnceLock::new();
    static COMMENT_RE: OnceLock<Regex> = OnceLock::new();

    let kw_re = KW_RE.get_or_init(|| Regex::new(r#"name="keywords" content="([^"]+)""#).unwrap());
    let desc_re = DESC_RE.get_or_init(|| Regex::new(r"您在查找“([^”]+)”吗").unwrap());
    let item_re = ITEM_RE.get_or_init(|| {
        Regex::new(r#"(?s)<li[^>]*class="[^"]*item[^"]*"[^>]*>(.*?)</li>"#).unwrap()
    });
    let vid_share_re = VID_SHARE_RE.get_or_init(|| Regex::new(r"share/video/(\d+)").unwrap());
    let vid_path_re = VID_PATH_RE.get_or_init(|| Regex::new(r"/video/(\d+)").unwrap());
    let item_title_re = ITEM_TITLE_RE.get_or_init(|| {
        Regex::new(r#"<h4[^>]*class="[^"]*video-title[^"]*"[^>]*>([^<]+)</h4>"#).unwrap()
    });
    let alt_re = ALT_RE.get_or_init(|| Regex::new(r#"alt="([^"]+)""#).unwrap());
    let cover_img_re = COVER_IMG_RE.get_or_init(|| {
        Regex::new(r#"<img[^>]*class="[^"]*video-img[^"]*"[^>]*src="([^"]+)""#).unwrap()
    });
    let cover_bg_re =
        COVER_BG_RE.get_or_init(|| Regex::new(r#"background-image:url\('([^']+)'\)"#).unwrap());
    let creator_re = CREATOR_RE.get_or_init(|| {
        Regex::new(r#"(?s)<h5[^>]*class="[^"]*video-creator[^"]*"[^>]*>(.*?)</h5>"#).unwrap()
    });
    let dur_re = DUR_RE.get_or_init(|| {
        Regex::new(r#"<div[^>]*class="[^"]*duration[^"]*"[^>]*>(\d+):(\d+)</div>"#).unwrap()
    });
    let comment_re = COMMENT_RE.get_or_init(|| Regex::new(r"(?s)<!--.*?-->").unwrap());

    let title = kw_re
        .captures(html)
        .or_else(|| desc_re.captures(html))
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("抖音专题_{zhuanti_id}"));

    let mut seen = HashSet::new();
    let mut items = Vec::new();
    for cap in item_re.captures_iter(html) {
        let block = &cap[1];
        let Some(vid) = vid_share_re
            .captures(block)
            .or_else(|| vid_path_re.captures(block))
            .and_then(|c| c.get(1))
            .map(|m| m.as_str().to_string())
        else {
            continue;
        };
        if !seen.insert(vid.clone()) {
            continue;
        }
        let item_title = item_title_re
            .captures(block)
            .or_else(|| alt_re.captures(block))
            .and_then(|c| c.get(1))
            .map(|m| m.as_str().trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("专题视频_{vid}"));
        let cover = cover_img_re
            .captures(block)
            .or_else(|| cover_bg_re.captures(block))
            .and_then(|c| c.get(1))
            .map(|m| m.as_str().replace("&amp;", "&"))
            .unwrap_or_default();
        let author_name = creator_re
            .captures(block)
            .and_then(|c| c.get(1))
            .map(|m| {
                comment_re
                    .replace_all(m.as_str(), "")
                    .replace('@', "")
                    .trim()
                    .to_string()
            })
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "抖音创作者".to_string());
        let duration = dur_re
            .captures(block)
            .and_then(|c| {
                let m: u64 = c.get(1)?.as_str().parse().ok()?;
                let s: u64 = c.get(2)?.as_str().parse().ok()?;
                Some(m * 60 + s)
            })
            .unwrap_or(0);
        let page_url = format!("https://www.douyin.com/video/{vid}");
        items.push(DouyinVideoItem {
            aweme_id: vid,
            title: item_title,
            cover,
            video_url: page_url.clone(),
            duration,
            author_name,
            author_avatar: String::new(),
            author_sec_uid: String::new(),
            ratio: "高清".to_string(),
            qualities: Vec::new(),
            selected_quality_url: page_url,
        });
    }
    ensure!(!items.is_empty(), "该专题页面暂未找到有效视频列表");
    Ok(DouyinParseResult {
        kind: DouyinResultKind::Zhuanti,
        title,
        items,
    })
}

pub fn map_user_item(u: &Value) -> DouyinUserItem {
    let avatar = first_url(u.get("avatar_thumb").or_else(|| u.get("avatar_medium")));
    let unique_id = u
        .get("unique_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| u.get("short_id").and_then(Value::as_str))
        .unwrap_or("")
        .to_string();
    DouyinUserItem {
        sec_uid: first_str(u.get("sec_uid")),
        uid: u
            .get("uid")
            .and_then(|v| {
                v.as_str()
                    .map(str::to_string)
                    .or_else(|| v.as_u64().map(|n| n.to_string()))
            })
            .unwrap_or_default(),
        nickname: u
            .get("nickname")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("未知用户")
            .to_string(),
        avatar,
        unique_id,
        signature: first_str(u.get("signature")),
        follower_count: u.get("follower_count").and_then(Value::as_u64).unwrap_or(0),
        total_favorited: u
            .get("total_favorited")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        aweme_count: u.get("aweme_count").and_then(Value::as_u64).unwrap_or(0),
    }
}

pub fn parse_user_search_json(
    json: &Value,
) -> std::result::Result<Vec<DouyinUserItem>, DouyinApiError> {
    let status = json.get("status_code").and_then(Value::as_i64);
    if status == Some(2483) {
        return Err(DouyinApiError::AuthRequired(
            "搜索创作者需要登录抖音账号，请点击「授权设置」完成授权后重试".to_string(),
        ));
    }
    let raw_list = json
        .get("user_list")
        .or_else(|| json.get("data"))
        .and_then(Value::as_array);
    if let Some(code) = status.filter(|&c| c != 0) {
        if raw_list.is_none() {
            let msg = json
                .get("status_msg")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("未知原因");
            return Err(DouyinApiError::Message(format!("搜索失败 ({code}): {msg}")));
        }
    }
    let users = raw_list
        .map(|arr| {
            arr.iter()
                .map(|item| map_user_item(item.get("user_info").unwrap_or(item)))
                .filter(|u| !u.sec_uid.is_empty())
                .collect()
        })
        .unwrap_or_default();
    Ok(users)
}

pub fn parse_user_posts_json(
    json: &Value,
    sec_uid: &str,
) -> std::result::Result<DouyinUserPostsPage, DouyinApiError> {
    let status = json.get("status_code").and_then(Value::as_i64);
    if status == Some(2483) {
        return Err(DouyinApiError::AuthRequired(
            "获取创作者主页作品需要登录抖音账号，请完成授权后重试".to_string(),
        ));
    }
    let raw_list = json
        .get("aweme_list")
        .and_then(Value::as_array)
        .map(|v| v.as_slice())
        .unwrap_or(&[]);
    let videos: Vec<DouyinVideoItem> = raw_list.iter().map(parse_aweme_item).collect();
    let has_more = json.get("has_more").and_then(Value::as_i64) == Some(1)
        || json.get("has_more").and_then(Value::as_bool) == Some(true);
    let max_cursor = json.get("max_cursor").and_then(Value::as_i64).unwrap_or(0);
    let user = raw_list
        .first()
        .and_then(|first| first.get("author"))
        .map(|author| {
            let mut u = map_user_item(author);
            if u.sec_uid.is_empty() {
                u.sec_uid = sec_uid.to_string();
            }
            u
        });
    Ok(DouyinUserPostsPage {
        videos,
        has_more,
        max_cursor,
        user,
    })
}

pub fn merge_paginated_videos(
    existing: &[DouyinVideoItem],
    new_page: Vec<DouyinVideoItem>,
    prev_cursor: i64,
    next_cursor: i64,
    has_more: bool,
) -> (Vec<DouyinVideoItem>, bool, i64) {
    let mut seen: HashSet<String> = existing.iter().map(|v| v.aweme_id.clone()).collect();
    let mut merged = existing.to_vec();
    let mut added = 0usize;
    for item in new_page {
        if seen.insert(item.aweme_id.clone()) {
            merged.push(item);
            added += 1;
        }
    }
    let can_continue = has_more && added > 0 && next_cursor > 0 && next_cursor != prev_cursor;
    (merged, can_continue, next_cursor)
}

pub fn encode_query_component(s: &str) -> String {
    percent_encoding::utf8_percent_encode(s, percent_encoding::NON_ALPHANUMERIC).to_string()
}

pub fn format_fans_count(n: u64) -> String {
    if n >= 10_000 {
        format!("{:.1} 万", n as f64 / 10_000.0)
    } else {
        n.to_string()
    }
}

pub fn format_duration(secs: u64) -> String {
    if secs == 0 {
        return String::new();
    }
    let m = secs / 60;
    let s = secs % 60;
    if m > 0 {
        format!("{m:02}:{s:02}")
    } else {
        format!("{s} 秒")
    }
}

pub fn is_douyin_page_url(url: &str) -> bool {
    url.starts_with("https://www.douyin.com/video/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn classify_douyin_inputs_and_share_texts() {
        assert_eq!(
            extract_url_from_text("7.43 复制打开抖音 https://v.douyin.com/iAbCdEf/ 看看"),
            "https://v.douyin.com/iAbCdEf/"
        );
        assert_eq!(
            classify_input(
                "https://www.douyin.com/video/7300000000000000000",
                "https://www.douyin.com/video/7300000000000000000"
            )
            .unwrap(),
            DouyinInput::Video {
                aweme_id: "7300000000000000000".into(),
                mix_id: None,
                raw_url: "https://www.douyin.com/video/7300000000000000000".into(),
            }
        );
        assert_eq!(
            classify_input(
                "https://www.douyin.com/collection/7300000000000000001",
                "https://www.douyin.com/collection/7300000000000000001"
            )
            .unwrap(),
            DouyinInput::Mix {
                id: "7300000000000000001".into(),
                raw_url: "https://www.douyin.com/collection/7300000000000000001".into(),
            }
        );
        assert!(matches!(
            classify_input("https://m.douyin.com/zhuanti/7300000000000000002", "").unwrap(),
            DouyinInput::Zhuanti { id, .. } if id == "7300000000000000002"
        ));
        assert!(matches!(
            classify_input("https://www.douyin.com/user/MS4wLjABAAAA123", "").unwrap(),
            DouyinInput::User { sec_uid, .. } if sec_uid == "MS4wLjABAAAA123"
        ));
        assert!(classify_input("没有链接", "").is_err());
    }

    #[test]
    fn parse_aweme_qualities_and_pagination_dedup() {
        let item = json!({
            "aweme_id": "7300000000000000000",
            "desc": "测试视频标题\n第二行简介",
            "author": { "nickname": "作者甲", "sec_uid": "MS4wLj1" },
            "video": {
                "duration": 12500,
                "ratio": "1080p",
                "play_addr": { "url_list": ["https://v5.douyinvod.com/aweme/v1/play/?id=default"] },
                "bit_rate": [
                    {
                        "gear_name": "adapt_lowest_720_1",
                        "quality_type": 20,
                        "bit_rate": 1200000,
                        "play_addr": { "height": 720, "url_list": ["https://v5.douyinvod.com/aweme/v1/play/?id=720"] }
                    },
                    {
                        "gear_name": "normal_1080_0",
                        "quality_type": 10,
                        "bit_rate": 3200000,
                        "play_addr": { "height": 1080, "url_list": ["https://v5.douyinvod.com/aweme/v1/play/?id=1080"] }
                    }
                ]
            }
        });
        let parsed = parse_aweme_item(&item);
        assert_eq!(parsed.title, "测试视频标题");
        assert_eq!(parsed.duration, 13);
        assert_eq!(parsed.qualities.len(), 2);
        assert!(parsed.qualities[0].label.starts_with("1080P 超清"));
        assert!(parsed.qualities[1].label.starts_with("720P 高清"));

        let mut dup = parsed.clone();
        dup.aweme_id = "7300000000000000000".into();
        let mut p2 = parsed.clone();
        p2.aweme_id = "7300000000000000099".into();

        let (merged, more, cursor) = merge_paginated_videos(&[parsed], vec![dup, p2], 0, 100, true);
        assert_eq!(merged.len(), 2);
        assert!(more);
        assert_eq!(cursor, 100);

        let (stalled, more2, _) = merge_paginated_videos(&merged, vec![], 100, 100, true);
        assert_eq!(stalled.len(), 2);
        assert!(!more2);
    }

    #[test]
    fn parse_creator_search_and_2483_error() {
        let auth_err = json!({ "status_code": 2483 });
        assert!(matches!(
            parse_user_search_json(&auth_err),
            Err(DouyinApiError::AuthRequired(_))
        ));

        let ok = json!({
            "status_code": 0,
            "user_list": [{
                "user_info": {
                    "sec_uid": "MS4wLjABC",
                    "uid": "123",
                    "nickname": "同名创作者",
                    "unique_id": "dy_id_01",
                    "follower_count": 25000,
                    "aweme_count": 42
                }
            }]
        });
        let users = parse_user_search_json(&ok).unwrap();
        assert_eq!(users.len(), 1);
        assert_eq!(users[0].unique_id, "dy_id_01");
        assert_eq!(users[0].aweme_count, 42);
        assert_eq!(format_fans_count(users[0].follower_count), "2.5 万");
    }

    #[test]
    fn parse_zhuanti_html_items() {
        let html = r#"
        <html><head><meta name="keywords" content="测试专题"></head><body>
        <ul>
          <li class="item"><a href="/share/video/7300000000000000123"><img class="video-img" src="https://p3.douyinpic.com/a.jpg?a=1&amp;b=2"><h4 class="video-title">第一条</h4><h5 class="video-creator">@<!-- -->作者A</h5><div class="duration">01:05</div></a></li>
          <li class="item"><a href="/share/video/7300000000000000123"><h4 class="video-title">重复</h4></a></li>
        </ul></body></html>"#;
        let res = parse_zhuanti_html(html, "999").unwrap();
        assert_eq!(res.title, "测试专题");
        assert_eq!(res.items.len(), 1);
        assert_eq!(res.items[0].duration, 65);
        assert_eq!(res.items[0].author_name, "作者A");
        assert_eq!(res.items[0].cover, "https://p3.douyinpic.com/a.jpg?a=1&b=2");
    }
}
