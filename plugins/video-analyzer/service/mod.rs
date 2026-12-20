//! One bounded worker per window. Commands and polling never wait on media or HTTP.
use crate::prefs::Service as Preferences;
use anyhow::{bail, ensure, Context, Result};
use dj_studio::analyzer::*;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard,
    },
    thread,
    time::{Duration, Instant},
};
mod assets;
mod media;
mod sources;
#[cfg(test)]
mod tests;

#[derive(Default)]
struct State {
    view: View,
    jobs: Vec<Job>,
    choices: Vec<sources::Source>,
    next: u64,
    batch: u64,
    active: Option<(u64, Instant)>,
    probe_snapshot: Option<assets::ProbeSnapshot>,
}
struct Job {
    source: sources::Source,
    data: Detail,
    batch: u64,
    // Files in the profile are not authority to send arbitrary image bytes.
    hashes: Vec<String>,
    fallback: Option<tempfile::TempDir>,
}
impl State {
    fn index(&self, id: u64) -> Result<usize> {
        self.view
            .tasks
            .iter()
            .position(|x| x.id == id)
            .context("任务不存在")
    }
    fn add(&mut self, source: sources::Source) {
        self.next += 1;
        self.view.tasks.push(Task {
            id: self.next,
            name: source.title(),
            stage: "待处理".into(),
            ..Default::default()
        });
        self.jobs.push(Job {
            source,
            data: Detail::default(),
            batch: 0,
            hashes: vec![],
            fallback: None,
        });
        self.view.selected = self.next;
    }
    fn snapshot(&self) -> View {
        let mut v = self.view.clone();
        if let Ok(i) = self.index(v.selected) {
            v.detail = self.jobs[i].data.clone();
            if v.tasks[i].review {
                v.detail.same_batch = self
                    .jobs
                    .iter()
                    .zip(&v.tasks)
                    .filter(|(j, t)| {
                        t.id != v.selected && t.review && j.batch == self.jobs[i].batch
                    })
                    .map(|(_, t)| t.name.clone())
                    .collect()
            }
        }
        if let Some((id, t)) = self.active {
            if let Ok(i) = self.index(id) {
                v.tasks[i].elapsed = t.elapsed().as_secs()
            }
        }
        v
    }
    fn model(&mut self, root: &Path) {
        self.view.binding.clear();
        self.view.model = "请在应用设置为视频分析分配视觉模型".into();
        if let Ok(v) = crate::ai::Service::public_view(root) {
            if let Some(p) = v.chat("video-analyzer") {
                self.view.binding = dj_studio::selection(p);
                self.view.model = format!("{} · {} · {}", p.name, p.model, p.base_url);
            }
        }
    }
}
#[derive(Clone)]
struct Worker {
    root: PathBuf,
    state: Arc<Mutex<State>>,
    cancel: Arc<AtomicBool>,
}
impl Worker {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }
    fn check(&self) -> Result<()> {
        ensure!(!self.cancel.load(Ordering::Acquire), "已停止");
        Ok(())
    }
    fn stage(&self, text: impl Into<String>) {
        let mut s = self.lock();
        s.view.stage = text.into();
        if let Some((id, _)) = s.active {
            if let Ok(i) = s.index(id) {
                s.view.tasks[i].stage = s.view.stage.clone()
            }
        }
    }
    fn spawn(&self, action: impl FnOnce(&Worker) -> Result<()> + Send + 'static) -> Result<()> {
        self.cancel.store(false, Ordering::Release);
        {
            let mut s = self.lock();
            ensure!(!s.view.busy, "已有后台任务");
            s.view.busy = true;
            s.view.stage = "准备中".into();
            s.view.notice.clear();
        }
        let worker = self.clone();
        thread::Builder::new()
            .name("video-analysis".into())
            .spawn(move || {
                let result =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| action(&worker)))
                        .unwrap_or_else(|_| Err(anyhow::anyhow!("后台处理异常，请检查组件并重试")));
                let mut s = worker.lock();
                if let Err(e) = result {
                    s.view.notice = format!("{e:#}")
                }
                s.active = None;
                s.view.busy = false;
                s.view.stage.clear();
                s.model(&worker.root);
            })
            .inspect_err(|_| {
                self.lock().view.busy = false;
            })?;
        Ok(())
    }
    fn process(&self, ids: Vec<u64>, settings: Settings) -> Result<()> {
        let batch = {
            let mut s = self.lock();
            s.batch += 1;
            s.batch
        };
        let mut failed = 0;
        for id in ids {
            self.check()?;
            let start = Instant::now();
            let (i, source) = {
                let mut s = self.lock();
                let i = s.index(id)?;
                s.active = Some((id, start));

                (i, s.jobs[i].source.clone())
            };
            let result = media::prepare(self, &source, &settings);
            let mut s = self.lock();
            s.active = None;
            s.view.tasks[i].elapsed = start.elapsed().as_secs();
            match result {
                Ok(prepared) => {
                    let job = &mut s.jobs[i];
                    job.batch = batch;
                    job.data = prepared.data;
                    job.hashes = prepared.hashes;
                    job.fallback = prepared.fallback;
                    let task = &mut s.view.tasks[i];
                    task.review = true;
                    task.chat_dirty = false;
                    task.has_report = false;
                    task.stage = "待核对 · 尚未发送".into();
                    task.finished = false;
                    task.incomplete = false;
                }
                Err(e) => {
                    failed += 1;
                    let t = &mut s.view.tasks[i];
                    t.review = false;
                    t.finished = true;
                    t.incomplete = true;
                    t.stage = format!("{e:#}");
                }
            }
        }
        self.check()?;
        self.lock().view.notice = format!("本地处理结束，失败 {failed} 项。请逐项核对或仅保存");
        Ok(())
    }

    fn generate(
        &self,
        id: u64,
        binding: &str,
        question: Option<&str>,
        prompt: &str,
        transcript: Option<&str>,
        sheets: bool,
    ) -> Result<()> {
        self.check()?;
        let start = Instant::now();
        let (i, system, user, images, dir) = {
            let mut s = self.lock();
            let i = s.index(id)?;
            let job = &s.jobs[i];
            let d = &job.data;
            let system = s.view.settings.system.clone();
            let mut user = match question {
                Some(q) => {
                    ensure!(
                        !q.trim().is_empty() && q.len() <= 16384 && !d.report.is_empty(),
                        "请填写追问并确认已有报告"
                    );
                    format!(
                        "首版报告\n{}\n历史追问\n{}\n本次提问\n{q}",
                        d.report, d.chat
                    )
                }
                None => {
                    ensure!(s.view.tasks[i].review, "请先核对本地处理结果");
                    let text = transcript.unwrap_or(&d.transcript);
                    ensure!(sheets || !text.trim().is_empty(), "至少保留一项字幕或分镜");
                    format!("本次指令：{prompt}\n按时间顺序排列的分镜及字幕：\n{text}")
                }
            };
            ensure!(
                user.len() <= 768 * 1024,
                "上下文超过 768 KiB，请精简内容或清空已保存的追问"
            );
            let images = if sheets {
                user.push_str("\n按附件顺序，每张分镜从左上起逐行排列，对应近似时间：");
                for &idx in &d.sent {
                    if let Some(line) = d.timeline.get(idx) {
                        user.push('\n');
                        user.push_str(line)
                    }
                }
                d.sent
                    .iter()
                    .map(|&n| (d.sheets[n].clone(), job.hashes[n].clone()))
                    .collect()
            } else {
                Vec::new()
            };
            let dir = PathBuf::from(&d.dir);
            s.active = Some((id, start));
            let data = &mut s.jobs[i].data;
            data.thinking.clear();
            if let Some(q) = question {
                data.chat
                    .push_str(&format!("\n\n## 提问\n{q}\n\n### 回答\n"))
            } else {
                data.report.clear()
            }
            (i, system, user, images, dir)
        };
        self.stage("等待模型响应");
        let result = (|| -> Result<()> {
            let mut ai = crate::ai::Service::open(&self.root)?;
            ai.set_proxy(Preferences::consumer(&self.root, false, false, true)?.proxy()?);
            let mut frames = Vec::new();
            for (path, sha) in images {
                self.check()?;
                let data = assets::bounded_read(Path::new(&path), 3 << 20)?;
                ensure!(assets::hash(&data) == sha, "分镜文件已变化，请重新预处理");
                frames.push(data);
            }
            ai.analyze_video(binding, &system, &user, &frames, |thinking, delta| {
                self.check()?;
                let mut s = self.lock();
                self.check()?;
                let data = &mut s.jobs[i].data;
                let out = if thinking {
                    &mut data.thinking
                } else if question.is_some() {
                    &mut data.chat
                } else {
                    &mut data.report
                };
                ensure!(
                    out.len() + delta.len() <= 512 * 1024,
                    "输出达到 512 KiB 限制"
                );
                out.push_str(delta);
                s.view.stage = if thinking {
                    "模型正在思考"
                } else {
                    "正在生成"
                }
                .into();
                Ok(())
            })?;
            self.check()
        })();
        let mut s = self.lock();
        s.active = None;
        let data = &mut s.jobs[i].data;
        let output = if question.is_some() {
            &mut data.chat
        } else {
            &mut data.report
        };
        let partial = result.is_err();
        if partial && !output.is_empty() {
            output.push_str("\n\n> 未完成，生成中断。\n")
        }
        let content = output.clone();
        let task = &mut s.view.tasks[i];
        task.elapsed = start.elapsed().as_secs();
        if question.is_some() {
            task.chat_dirty = true;
        }
        if question.is_none() {
            task.has_report = !content.is_empty();
            task.incomplete = partial;
            task.review = partial;
            task.finished = !partial;
        }
        task.stage = match &result {
            Ok(_) => "已完成".into(),
            Err(e) => format!("未完成 · {e:#}"),
        };
        drop(s);
        if question.is_none() && !content.is_empty() {
            save_text(&dir, if partial { "未完成" } else { "分析报告" }, &content)?;
        }
        result
    }
}
fn save_text(dir: &Path, name: &str, content: &str) -> Result<PathBuf> {
    use std::io::Write;
    let path = dir.join(format!(
        "{name}-{}-{:08x}.md",
        chrono::Local::now().format("%Y%m%d-%H%M%S"),
        rand::random::<u32>()
    ));
    let mut out = fs::File::create_new(&path).context("结果目录不可写，仍可在界面复制")?;
    out.write_all(content.as_bytes())?;
    out.sync_all()?;
    Ok(path)
}
pub struct Service {
    worker: Worker,
}
impl Drop for Service {
    fn drop(&mut self) {
        self.worker.cancel.store(true, Ordering::Release)
    }
}
impl Service {
    pub fn new(root: &Path) -> Result<Self> {
        let mut s = State::default();
        match dj_profile::vault::load(&root.join("analyzer.dat")) {
            Ok(settings) if valid(&settings) => s.view.settings = settings,
            _ => s.view.notice = "无法读取视频分析偏好，使用默认值；原文件保留".into(),
        }
        s.model(root);
        Ok(Self {
            worker: Worker {
                root: root.to_owned(),
                state: Arc::new(Mutex::new(s)),
                cancel: Default::default(),
            },
        })
    }
    pub fn handle(&mut self, op: Op) -> Result<View> {
        let w = &self.worker;
        let mut s = w.lock();
        if s.view.busy && !matches!(op, Op::Refresh | Op::Select(_) | Op::Cancel) {
            bail!("后台处理中，请等待或停止")
        }
        if !matches!(op, Op::Refresh | Op::Select(_)) {
            s.view.notice.clear()
        }
        match op {
            Op::Refresh => {
                if !s.view.busy {
                    s.model(&w.root)
                }
            }
            Op::Select(id) => {
                s.index(id)?;
                s.view.selected = id
            }
            Op::Cancel => {
                w.cancel.store(true, Ordering::Release);
                s.view.stage = "停止中，等待当前 I/O 结束".into()
            }
            Op::Configure(cfg) => {
                ensure!(valid(&cfg), "偏好值无效或提示词过长");
                dj_profile::vault::save(&w.root.join("analyzer.dat"), &cfg)?;
                let model_idx = cfg.model;
                let st = &mut *s;
                st.view.settings = cfg;
                assets::refresh_model_status(
                    &w.root,
                    model_idx,
                    &mut st.probe_snapshot,
                    &mut st.view,
                );
                st.view.notice = "已保存分析偏好".into()
            }
            Op::InstallModel(index) => {
                ensure!(index < MODELS.len(), "无效的语音模型");
                if s.view.settings.model != index {
                    let mut next = s.view.settings.clone();
                    next.model = index;
                    dj_profile::vault::save(&w.root.join("analyzer.dat"), &next)?;
                    let st = &mut *s;
                    st.view.settings = next;
                    assets::refresh_model_status(
                        &w.root,
                        index,
                        &mut st.probe_snapshot,
                        &mut st.view,
                    );
                }
                let cfg = s.view.settings.clone();
                drop(s);
                w.spawn(move |w| assets::manage(w, Op::InstallModel(index), &cfg))?;
                return Ok(w.lock().snapshot());
            }
            Op::Add(paths) => {
                ensure!(paths.len() + s.jobs.len() <= 128, "队列上限 128 项");
                let mut skip = 0;
                for p in paths {
                    if sources::local(Path::new(&p)) && !s.jobs.iter().any(|j| j.source.is_path(&p))
                    {
                        s.add(sources::Source::Local(p))
                    } else {
                        skip += 1
                    }
                }
                s.view.notice = format!("已跳过 {skip} 项重复、不支持或不存在的来源");
            }
            Op::Remove(id) => {
                for i in (0..s.jobs.len()).rev() {
                    if id.map_or(s.view.tasks[i].finished, |v| v == s.view.tasks[i].id) {
                        s.jobs.remove(i);
                        s.view.tasks.remove(i);
                    }
                }
                if s.index(s.view.selected).is_err() {
                    s.view.selected = s.view.tasks.first().map_or(0, |t| t.id)
                }
            }
            Op::SaveOnly(id) => {
                let i = s.index(id)?;
                let t = &mut s.view.tasks[i];
                ensure!(t.review, "请先预处理");
                t.stage = "仅本地保存".into();
                t.review = false;
                t.finished = true;
            }
            Op::Reveal(id) => {
                let i = s.index(id)?;
                let dir = &s.jobs[i].data.dir;
                ensure!(!dir.is_empty(), "尚无结果目录");
                crate::prefs::platform::show(Path::new(dir))?
            }
            Op::ClearChat(id) => {
                let i = s.index(id)?;
                s.jobs[i].data.chat.clear();
                s.view.tasks[i].chat_dirty = false;
            }
            Op::SaveChat(id) => {
                let i = s.index(id)?;
                let d = &s.jobs[i].data;
                ensure!(!d.chat.is_empty(), "还没有追问");
                let file = save_text(Path::new(&d.dir), "追问", &d.chat)?;
                s.view.tasks[i].chat_dirty = false;
                s.view.notice = format!("已保存至 {}", file.display());
            }
            Op::Runtime => crate::prefs::platform::open_validated_url(
                "https://aka.ms/vs/17/release/vc_redist.x64.exe",
            )?,
            action => {
                let cfg = s.view.settings.clone();
                drop(s);
                w.spawn(move |w| match action {
                    Op::Parse(input) => sources::resolve(w, input),
                    Op::Enqueue { indices, quality } => sources::enqueue(w, indices, quality),
                    Op::Probe | Op::Import(_) | Op::Install(_) => assets::manage(w, action, &cfg),
                    Op::Run(id) => {
                        let ids = w
                            .lock()
                            .view
                            .tasks
                            .iter()
                            .filter(|t| {
                                id.map_or(!t.review && (!t.finished || t.incomplete), |x| x == t.id)
                            })
                            .map(|t| t.id)
                            .collect::<Vec<_>>();
                        ensure!(!ids.is_empty(), "没有待处理任务");
                        w.process(ids, cfg)
                    }
                    Op::Send {
                        id,
                        binding,
                        prompt,
                        transcript,
                        reuse,
                        sheets,
                    } => {
                        ensure!(
                            prompt.len() <= 16384 && transcript.len() <= 512 * 1024,
                            "请精简提示词或字幕"
                        );
                        let others = {
                            let s = w.lock();
                            let i = s.index(id)?;
                            let batch = s.jobs[i].batch;
                            s.view
                                .tasks
                                .iter()
                                .enumerate()
                                .filter(|(n, t)| {
                                    reuse && t.id != id && t.review && s.jobs[*n].batch == batch
                                })
                                .map(|(_, t)| t.id)
                                .collect::<Vec<_>>()
                        };
                        w.generate(id, &binding, None, &prompt, Some(&transcript), sheets)?;
                        for other in others {
                            w.check()?;
                            w.generate(other, &binding, None, &prompt, None, sheets)?
                        }
                        Ok(())
                    }
                    Op::Ask {
                        id,
                        binding,
                        question,
                        sheets,
                    } => w.generate(id, &binding, Some(&question), "", None, sheets),
                    Op::Ingest { id, chat } => {
                        let proposal = {
                            let s = w.lock();
                            let i = s.index(id)?;
                            let d = &s.jobs[i].data;
                            let text = if chat { &d.chat } else { &d.report };
                            ensure!(!text.is_empty(), "没有可收录内容");
                            let title = format!(
                                "{} · {}",
                                if chat { "视频追问" } else { "视频报告" },
                                s.view.tasks[i].name
                            );
                            crate::Link::Proposal {
                                title: title.chars().take(120).collect(),
                                text: format!("来源：{}\n\n{text}", s.view.tasks[i].name),
                            }
                        };
                        w.check()?;
                        w.stage("知识库收录");
                        crate::route(dj_studio::KB, proposal)?;
                        w.lock().view.notice = "已发送到知识库，请核对待收录内容".into();
                        Ok(())
                    }
                    _ => unreachable!(),
                })?;
                return Ok(w.lock().snapshot());
            }
        }
        Ok(s.snapshot())
    }
}
fn valid(c: &Settings) -> bool {
    BUDGETS.contains(&c.budget)
        && c.model < MODELS.len()
        && c.language < LANGS.len()
        && c.engine <= 2
        && c.system.len() <= 16384
}
