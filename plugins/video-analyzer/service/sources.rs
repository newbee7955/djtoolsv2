use super::*;
use crate::studio::downloader_svc as downloader;
use dj_studio::downloader::{
    BiliEnqueuePage, DouyinEnqueueItem, DouyinVideoItem, Op as Download, TaskStatus,
};
use dj_video_downloader::bilibili::{self as bili, BiliId};
use serde_json::Value;

#[derive(Clone)]
pub(super) enum Source {
    Local(String),
    Bili {
        title: String,
        bvid: String,
        author: String,
        page: BiliEnqueuePage,
        quality: u32,
    },
    Douyin(Box<DouyinVideoItem>, usize),
}
impl Source {
    pub fn title(&self) -> String {
        let title = match self {
            Self::Local(path) => Path::new(path)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            Self::Bili { title, page, .. } if page.cid == 0 => title.clone(),
            Self::Bili { title, page, .. } => format!("{title} · P{} {}", page.page, page.part),
            Self::Douyin(item, _) => item.title.clone(),
        };
        title.chars().take(220).collect()
    }
    pub fn is_path(&self, p: &str) -> bool {
        matches!(self,Self::Local(path) if path.eq_ignore_ascii_case(p))
    }
    pub fn quality(&self, qn: u32) -> Result<Self> {
        ensure!([16, 32, 64, 80, 116].contains(&qn), "无效清晰度");
        let mut v = self.clone();
        match &mut v {
            Self::Local(_) => bail!("本地来源无需选择清晰度"),
            Self::Bili { quality, .. } => *quality = qn,
            Self::Douyin(item, index) => {
                let target = match qn {
                    116 => u32::MAX,
                    80 => 1080,
                    64 => 720,
                    32 => 480,
                    _ => 360,
                };
                *index = item
                    .qualities
                    .iter()
                    .position(|q| q.quality_type <= target)
                    .unwrap_or(item.qualities.len().saturating_sub(1));
            }
        }
        Ok(v)
    }
    fn operation(&self, retry: bool) -> Result<Download> {
        Ok(match self {
            Self::Bili {
                title,
                bvid,
                author,
                page,
                quality,
            } => Download::EnqueueBili {
                title: title.clone(),
                bvid: bvid.clone(),
                author: author.clone(),
                pages: vec![page.clone()],
                quality: if retry { (*quality).min(32) } else { *quality },
            },
            Self::Douyin(item, index) => {
                let quality = item.qualities.get(*index + usize::from(retry));
                Download::EnqueueDouyin {
                    items: vec![DouyinEnqueueItem {
                        aweme_id: item.aweme_id.clone(),
                        title: item.title.clone(),
                        author_name: item.author_name.clone(),
                        duration: item.duration,
                        url: quality
                            .map(|q| q.url.clone())
                            .unwrap_or_else(|| item.video_url.clone()),
                        quality_label: quality.map(|q| q.label.clone()).unwrap_or_default(),
                    }],
                }
            }
            _ => bail!("本地来源无需下载"),
        })
    }
}

pub fn local(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "mp4"
            | "avi"
            | "mkv"
            | "mov"
            | "m4v"
            | "flv"
            | "webm"
            | "ts"
            | "mts"
            | "m2ts"
            | "wmv"
            | "mpg"
            | "mpeg"
            | "3gp"
            | "ogv"
    ) && path.is_absolute()
        && !path.to_string_lossy().starts_with(r"\\")
        && path.is_file()
}
fn season_id(input: &str) -> Option<(u64, u64)> {
    let pattern=regex::Regex::new(r"(?i)(?:space\.bilibili\.com/|bilibili\.com/list/)([0-9]+)(?:/lists/|[^#\s]*[?&]sid=)([0-9]+)").ok()?;
    let c = pattern.captures(input)?;
    Some((c[1].parse().ok()?, c[2].parse().ok()?))
}
fn api(path: &str, proxy: Option<&str>) -> Result<Value> {
    downloader::http::request_json(
        &format!("https://api.bilibili.com/x/{path}"),
        &[("User-Agent", bili::DEFAULT_UA), ("Referer", bili::REFERER)],
        proxy,
        None,
        20,
    )
}
fn detail(id: BiliId, proxy: Option<&str>) -> Result<Value> {
    let query = match id {
        BiliId::Bvid(bv) => format!("bvid={bv}"),
        BiliId::Aid(av) => format!("aid={av}"),
        BiliId::ShortUrl(url) => {
            let response = downloader::http::request_bytes(
                &url,
                &[("User-Agent", bili::DEFAULT_UA)],
                proxy,
                None,
                20,
                false,
            )?;
            let bv = bili::extract_bvid_from_redirect(
                Some(&response.final_url),
                &String::from_utf8_lossy(&response.body),
            )
            .context("短链接未指向可解析视频")?;
            format!("bvid={bv}")
        }
    };
    api(&format!("web-interface/view?{query}"), proxy)
}
fn pages(b: bili::BiliVideoInfo, quality: u32) -> Vec<Source> {
    b.pages
        .into_iter()
        .take(600)
        .map(|p| Source::Bili {
            title: b.title.clone(),
            author: b.owner.name.clone(),
            bvid: b.bvid.clone(),
            quality,
            page: BiliEnqueuePage {
                page: p.page,
                part: p.part,
                cid: p.cid,
            },
        })
        .collect()
}
fn season_list(w: &Worker, mid: u64, season: u64, proxy: Option<&str>) -> Result<Vec<Source>> {
    let mut result = vec![];
    let mut seen = std::collections::HashSet::new();
    for page in 1..=20 {
        w.check()?;
        w.stage(format!("读取合集，第 {page} 页"));
        let response=api(&format!("polymer/web-space/seasons_archives_list?mid={mid}&season_id={season}&sort_reverse=false&page_num={page}&page_size=30"),proxy)?;
        let data = &response["data"];
        let items = data["archives"]
            .as_array()
            .context("合集不存在或平台暂不可用")?;
        let before = result.len();
        for item in items.iter().take(30) {
            let Some(BiliId::Bvid(bvid)) = item["bvid"].as_str().and_then(bili::extract_bili_id)
            else {
                continue;
            };
            if !seen.insert(bvid.clone()) {
                continue;
            }
            let title = item["title"]
                .as_str()
                .unwrap_or(&bvid)
                .chars()
                .take(220)
                .collect();
            result.push(Source::Bili {
                title,
                author: String::new(),
                bvid,
                quality: 80,
                page: BiliEnqueuePage {
                    page: 0,
                    cid: 0,
                    part: String::new(),
                },
            });
        }
        if result.len() == before
            || items.len() < 30
            || data["page"]["total"]
                .as_u64()
                .is_some_and(|total| total > 0 && result.len() as u64 >= total)
        {
            break;
        }
    }
    ensure!(!result.is_empty(), "合集没有可用视频");
    Ok(result)
}
pub fn enqueue(w: &Worker, indices: Vec<usize>, quality: u32) -> Result<()> {
    let (choices, capacity) = {
        let s = w.lock();
        ensure!(
            !indices.is_empty() && indices.len() + s.jobs.len() <= 128,
            "请选择分集，队列最多 128 项"
        );
        let choices = indices
            .into_iter()
            .map(|i| s.choices.get(i).context("选集已变化")?.quality(quality))
            .collect::<Result<Vec<_>>>()?;
        (choices, 128 - s.jobs.len())
    };
    let mut tasks = vec![];
    for source in choices {
        w.check()?;
        if let Source::Bili { page, bvid, .. } = &source {
            if page.cid == 0 {
                w.stage(format!("读取选中视频的分集 · {bvid}"));
                let proxy = Preferences::consumer(&w.root, false, false, true)?.proxy()?;
                let json = detail(BiliId::Bvid(bvid.clone()), proxy.as_deref())?;
                tasks.extend(pages(bili::parse_view_json(&json)?, quality));
                ensure!(
                    tasks.len() <= capacity,
                    "展开合集分 P 后超过 128 项，请减少选集"
                );
                continue;
            }
        }
        tasks.push(source);
    }
    ensure!(
        tasks.len() <= capacity && !tasks.is_empty(),
        "分集过多或无可用视频"
    );
    w.check()?;
    let mut s = w.lock();
    for task in tasks {
        s.add(task)
    }
    s.choices.clear();
    s.view.episodes.clear();
    Ok(())
}
pub fn resolve(w: &Worker, input: String) -> Result<()> {
    ensure!(
        !input.trim().is_empty() && input.len() <= 8192,
        "请输入视频链接或 BV 号"
    );
    {
        let mut s = w.lock();
        s.choices.clear();
        s.view.episodes.clear();
    }
    w.stage("正在解析视频与分集");
    let prefs = Preferences::consumer(&w.root, false, true, true)?;
    let proxy = prefs.proxy()?;
    let choices = if let Some((mid, season)) = season_id(&input) {
        season_list(w, mid, season, proxy.as_deref())?
    } else if let Some(id) = bili::extract_bili_id(&input) {
        let json = detail(id, proxy.as_deref())?;
        let b = bili::parse_view_json(&json)?;
        let season = &json["data"]["ugc_season"];
        if let Some(sid) = season["id"].as_u64() {
            season_list(
                w,
                season["mid"].as_u64().unwrap_or(b.owner.mid),
                sid,
                proxy.as_deref(),
            )
            .or_else(|err| {
                w.lock().view.notice = format!("合集暂不可用，仅展示当前视频分集（{err}）");
                Ok::<_, anyhow::Error>(pages(b, 80))
            })?
        } else {
            pages(b, 80)
        }
    } else {
        let mut resolver = downloader::Service::new(&w.root);
        let v = resolver.handle(Download::ParseDouyin { input }, &prefs)?;
        v.douyin_result
            .context("未返回可用分集，请检查链接和应用设置中的授权")?
            .items
            .into_iter()
            .take(512)
            .map(|d| Source::Douyin(Box::new(d), 0))
            .collect()
    };
    w.check()?;
    ensure!(!choices.is_empty(), "没有可用分集");
    let mut s = w.lock();
    s.view.episodes = choices.iter().map(Source::title).collect();
    s.choices = choices;
    Ok(())
}
pub fn download(w: &Worker, source: &Source, retry: bool) -> Result<PathBuf> {
    if let Source::Local(p) = source {
        ensure!(local(Path::new(p)), "文件不可用");
        return Ok(p.into());
    }
    w.stage(if retry {
        "来源无效，尝试备用清晰度"
    } else {
        "准备下载"
    });
    let prefs = Preferences::consumer(&w.root, false, true, true)?;
    let mut service = downloader::Service::new(&w.root);
    let view = service.handle(source.operation(retry)?, &prefs)?;
    let task_id = view
        .tasks
        .first()
        .context("下载任务未创建")?
        .task_id
        .clone();
    let started = Instant::now();
    loop {
        if w.check().is_err() || started.elapsed() > Duration::from_secs(3600) {
            let _ = service.handle(Download::CancelTask { task_id }, &prefs);
            w.check()?;
            bail!("下载超时，请重试")
        }
        let task = service
            .analyzer_tasks()
            .into_iter()
            .find(|t| t.task_id == task_id)
            .context("下载任务已丢失")?;
        match task.status {
            TaskStatus::Completed => return Ok(task.save_path.into()),
            TaskStatus::Cancelled | TaskStatus::Failed => {
                bail!("{}", task.error.unwrap_or_else(|| "下载中断".into()))
            }
            TaskStatus::Merging => w.stage("正在合并音视频"),
            _ => w.stage(format!(
                "下载 {} KiB · {} · {}",
                task.downloaded_bytes / 1024,
                task.speed,
                task.quality
            )),
        }
        thread::sleep(Duration::from_millis(750));
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bili_season_selection() {
        for input in [
            "https://space.bilibili.com/123/lists/456?type=season",
            "https://space.bilibili.com/123/channel/collectiondetail?sid=456",
            "https://www.bilibili.com/list/123?sid=456",
        ] {
            assert_eq!(season_id(input), Some((123, 456)));
        }
        assert!(season_id("https://invalid.test/list/123?sid=456").is_none());
        let item = Source::Bili {
            title: "episode".into(),
            author: "u".into(),
            page: BiliEnqueuePage {
                cid: 23,
                part: "intro".into(),
                page: 2,
            },
            bvid: "BV1xx411c7mD".into(),
            quality: 80,
        };
        assert!(item.quality(96).is_err());
        let selected = item.quality(64).unwrap();
        assert!(matches!(
            selected.operation(false),
            Ok(Download::EnqueueBili { quality: 64, .. })
        ));
        assert!(matches!(
            selected.operation(true),
            Ok(Download::EnqueueBili { quality: 32, .. })
        ));
    }
}
