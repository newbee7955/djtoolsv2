//! A trial has no writer, model, attachment store or history handle.
use super::*;
use dj_knowledge::segments::{self, Segment};
use dj_studio::processing::{Preview, Recipe, Status};
use std::fs::File;

pub(super) struct Trial {
    pub metadata: Metadata,
    pub view: Preview,
    pub rev: i64,
    pub hash: [u8; 32],
}
#[derive(serde::Deserialize)]
struct Payload {
    status: Status,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    groups: Vec<(usize, usize, String)>,
}
pub(super) struct Parsed {
    pub status: Status,
    pub reason: String,
    pub text: String,
    pub segments: Vec<Segment>,
}
pub(super) fn needs_confirmation(recipe: Recipe, link_only: bool) -> bool {
    recipe == Recipe::Document || link_only
}
pub(super) fn samples(n: usize) -> Vec<usize> {
    if n == 0 {
        return vec![];
    }
    let mut v = vec![0, n / 2, n - 1];
    v.dedup();
    v
}
impl Parsed {
    fn stopped(status: Status, reason: &str) -> Self {
        Self {
            status,
            reason: reason.into(),
            text: String::new(),
            segments: vec![],
        }
    }
    pub fn samples(&self) -> Vec<(String, String)> {
        samples(self.segments.len())
            .into_iter()
            .map(|i| {
                let s = &self.segments[i];
                (
                    format!("第 {} 段 {}", i + 1, s.label),
                    self.text[s.range.clone()].chars().take(300).collect(),
                )
            })
            .collect()
    }
    pub fn hash(&self) -> Result<[u8; 32]> {
        Ok(Sha256::digest(serde_json::to_vec(&(
            self.status,
            &self.text,
            &self.segments,
        ))?)
        .into())
    }
}
pub(super) fn parse(
    e: &scan::Entry,
    recipe: Recipe,
    mut worker: impl FnMut(&str, File) -> Result<String>,
) -> Result<Parsed> {
    if e.card.blocked {
        return Ok(Parsed::stopped(Status::Blocked, &e.card.status));
    }
    let file = e.check()?;
    if e.link_only {
        return Ok(if e.card.size > 100 << 20 {
            Parsed::stopped(Status::Limit, "文件超过 100 MiB，无法提取正文")
        } else {
            Parsed::stopped(Status::Unsupported, "当前格式不支持提取正文")
        });
    }
    let mut groups = vec![];
    let text = if scan::image(&e.ext) {
        let mut bytes = vec![];
        file.take(104857601).read_to_end(&mut bytes)?;
        ensure!(hex::encode(Sha256::digest(&bytes)) == e.hash, "文件已变化");
        match ocr_image(&bytes) {
            Ok(text) => text.replace("\r\n", "\n"),
            Err(_) if decode_image(&bytes).is_err() => {
                return Ok(Parsed::stopped(Status::Failed, "图片损坏或超过解码限制"))
            }
            Err(_) => {
                return Ok(Parsed::stopped(
                    Status::Empty,
                    "未识别到文字，请检查本机 OCR",
                ))
            }
        }
    } else {
        let ext = match e.ext.as_str() {
            "docx" | "xlsx" | "xls" | "ods" | "pptx" | "pdf" | "html" | "htm" | "json"
            | "jsonl" => e.ext.as_str(),
            _ => "txt",
        };
        let mut extract = |kind: &str, f| -> Result<Payload> {
            let raw = worker(&format!("k2:{kind}"), f)?;
            serde_json::from_str(&raw).context("请更新文档提取器后重试")
        };
        let mut payload = extract(ext, file)?;
        if matches!(ext, "json" | "jsonl")
            && payload.status == Status::Failed
            && recipe == Recipe::Legacy
        {
            payload = extract("txt", e.check()?)?;
        }
        if payload.status != Status::Text {
            return Ok(Parsed::stopped(payload.status, &payload.reason));
        }
        groups = payload.groups;
        payload.text
    };
    crate::progress::check()?;
    e.check()?;
    if text.len() > kb::MAX_BODY_BYTES {
        return Ok(Parsed::stopped(Status::Limit, "知识正文超过 2 MiB"));
    }
    if text.len() > 512 << 10 {
        return Ok(Parsed::stopped(Status::Limit, "提取文本超过 512 KiB"));
    }
    if text.trim().is_empty() {
        return Ok(Parsed::stopped(Status::Empty, "未找到可提取的文字"));
    }
    ensure!(
        !text.contains('\0') && !text.contains("\r\n"),
        "正文格式无效"
    );
    let segments = split_text(&text, groups, recipe)?;
    Ok(Parsed {
        status: Status::Text,
        reason: String::new(),
        text,
        segments,
    })
}

fn split_text(
    text: &str,
    groups: Vec<(usize, usize, String)>,
    recipe: Recipe,
) -> Result<Vec<Segment>> {
    let segments = if recipe != Recipe::Document {
        segments::legacy(text)
    } else if groups.is_empty() {
        segments::document(text)
    } else {
        let mut end = 0;
        let mut blocks = vec![];
        for (a, b, label) in groups {
            ensure!(
                a == end && a < b && text.get(a..b).is_some(),
                "工作表范围无效"
            );
            blocks.push(Segment {
                range: a..b,
                label: label.chars().take(96).collect(),
            });
            end = b;
        }
        ensure!(end == text.len(), "工作表范围不完整");
        segments::blocks(text, blocks)
    };

    Ok(segments)
}

/// The source tracker consumes the same bounded worker response as capture.
pub(in crate::studio) fn structured(raw: &str) -> Result<(String, Vec<Segment>)> {
    let p: Payload = serde_json::from_str(raw).context("请更新文档提取器后重试")?;
    ensure!(
        p.status == Status::Text,
        "{} · {}",
        p.status.label(),
        p.reason
    );
    ensure!(
        p.text.len() <= 512 << 10
            && !p.text.trim().is_empty()
            && !p.text.contains('\0')
            && !p.text.contains("\r\n"),
        "正文为空、超限或格式无效"
    );
    let parts = split_text(&p.text, p.groups, Recipe::Document)?;
    Ok((p.text, parts))
}
impl Studio {
    pub(super) fn preview_file(
        &mut self,
        token: u64,
        index: usize,
        mut input: dj_studio::processing::PreviewInput,
        settings: bool,
        confirmed: Option<(&Metadata, Option<bool>)>,
        prepared: Option<(Parsed, dj_studio::processing::Policy)>,
    ) -> Result<()> {
        self.scan.preview = None;
        ensure!(token != 0 && self.scan.token == token, "请重新扫描");
        let e = self.scan.files.get(index).context("文件已变化")?;
        input.category = input.category.trim().to_owned();
        let category = input.category.as_str();
        let private = input.private;
        let once = input.once;
        let category = if category.trim().is_empty() {
            if scan::image(&e.ext) {
                "图片"
            } else {
                "本地资料"
            }
        } else {
            category.trim()
        };
        let db = Connection::open_with_flags(
            self.home.join("knowledge.sqlite3"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        let policy = processing::policy(&db, category)?;
        let selected = dj_studio::processing::choose(policy.recipe, None, once);
        let recipe = if selected == Recipe::Document {
            selected
        } else {
            Recipe::Legacy
        };
        let parsed = if let Some((parsed, previous)) = prepared {
            ensure!(
                previous == policy && recipe == Recipe::Legacy,
                "策略已变化，请重新预览"
            );
            parsed
        } else {
            parse(e, recipe, |ext, f| {
                self.library.run("extract", "", ext, Some(f))
            })?
        };
        let mut reason = parsed.reason.clone();
        let mut metadata = Metadata::default();
        if let Some((source, _)) = confirmed {
            metadata.tags = source.tags.clone();
            metadata.kind = source.kind.clone();
            if !metadata.tags.is_empty() {
                reason.push_str(&format!(" 标签：{}", metadata.tags.join("、")))
            }
            if !metadata.kind.is_empty() {
                reason.push_str(&format!(" 类型：{}", metadata.kind))
            }
        }
        if selected != recipe {
            reason.push_str(" 本来源不适用，沿用原方式。")
        }
        if e.card.duplicate {
            reason.push_str(" 检测到重复，提交时重新查重。")
        }
        let private = private
            || kb::sensitive(category)
            || metadata.tags.iter().any(|t| kb::sensitive(t))
            || self.options.private_first
            || processing::private_space(&db, category)?
            || kb::sensitive(&parsed.text)
            || kb::sensitive(&clean_title(&e.card.name));
        crate::progress::check()?;
        let category = category.to_owned();
        self.scan.preview = Some(Trial {
            metadata,
            hash: parsed.hash()?,
            rev: policy.rev,
            view: Preview {
                input,
                settings,
                from_confirmation: confirmed.is_some(),
                archive: confirmed.and_then(|(_, a)| a),
                index,
                nonce: rand::random(),
                category,
                recipe,
                private,
                status: parsed.status,
                reason,
                count: parsed.segments.len(),
                samples: parsed.samples(),
            },
        });
        Ok(())
    }
}
