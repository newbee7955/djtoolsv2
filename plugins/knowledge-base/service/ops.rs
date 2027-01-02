use super::*;
impl Studio {
    pub(super) fn knowledge(&mut self, op: Op) -> Result<Update> {
        use Op::*;
        let files = |v: fs::View| -> Result<Update> { Ok(Update::Files(Box::new(v))) };
        let note = |v: kb::View| -> Result<Update> { Ok(Update::Knowledge(Box::new(v))) };
        match op {
            Knowledge(cmd) => {
                self.library.ensure_ready()?;
                if let Note::List {
                    filter: kb::Filter::Search,
                    query,
                    offset,
                } = &cmd
                {
                    return note(self.search_page(
                        query,
                        *offset,
                        None,
                        &Default::default(),
                        false,
                    )?);
                }
                ensure!(!matches!(cmd, Note::Sync { .. }), "需预览并确认导入");
                let published = matches!(
                    cmd,
                    Note::Change {
                        action: kb::Action::Publish,
                        ..
                    }
                );
                let mut view = self.kb.handle(cmd)?;
                if published {
                    if let Some(card) = view.selected.as_ref() {
                        if self.remind_vectors(&[(card.id, card.version)]) {
                            view.notice = "已发布。可在知识库设置检查语义覆盖并补建缺失片段".into();
                        }
                    }
                }
                note(view)
            }
            Propose { title, text } => {
                self.library.ensure_ready()?;
                let draft = proposed_note(title, text, self.options.private_first);
                note(self.kb.handle(Note::Capture(draft))?)
            }
            PreviewBatch(paths) => {
                self.library.ensure_ready()?;
                let source = format!("工作区-{}", self.files.root_id());
                let items = self
                    .files
                    .documents(&paths)?
                    .into_iter()
                    .map(|d| kb::Draft {
                        title: clean_title(&d.path),
                        reference: d.path,
                        body: d.text,
                        category: "工作区".into(),
                        ..Default::default()
                    })
                    .collect();
                self.preview(source, items)
            }
            PreviewSource(path) => {
                let p = session::local_file(&path)?;
                let f = session::pinned_local(p, true)?
                    .pop()
                    .context("文件不存在")?;
                let ext = p
                    .extension()
                    .and_then(|v| v.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                ensure!(
                    ext.len() <= 12 && f.metadata()?.len() <= 100 << 20,
                    "导入文件最大 100 MiB"
                );
                let body = self.library.run("extract", "", &ext, Some(f))?;
                let category = if matches!(ext.as_str(), "json" | "jsonl") {
                    "AI 会话"
                } else {
                    "本地资料"
                };
                self.preview(
                    "本地文件".into(),
                    vec![kb::Draft {
                        title: clean_title(&path),
                        reference: hex::encode(Sha256::digest(path.to_lowercase())),
                        body,
                        category: category.into(),
                        ..Default::default()
                    }],
                )
            }
            PreviewRemote(settings) => {
                self.library.ensure_ready()?;
                let (source, items, warnings) =
                    remote::fetch_with_report(&settings, self.prefs.proxy()?.as_deref())?;
                let mut update = self.preview(source, items)?;
                if !warnings.is_empty() {
                    let note = warnings.join("；");
                    match &mut update {
                        Update::Knowledge(v) => {
                            if v.notice.is_empty() {
                                v.notice = note;
                            } else {
                                v.notice.push_str("；");
                                v.notice.push_str(&note);
                            }
                        }
                        Update::Notice(s) => {
                            if s.is_empty() {
                                *s = note;
                            } else {
                                s.push_str("；");
                                s.push_str(&note);
                            }
                        }
                        _ => {}
                    }
                }
                Ok(update)
            }
            Commit(nonce) => {
                let p = self.pending.take().context("请重新选择来源")?;
                ensure!(
                    nonce == p.nonce && p.created.elapsed().as_secs() <= 300,
                    "确认过期，请重新预览"
                );
                self.library.ensure_ready()?;
                note(self.kb.handle(Note::Sync {
                    source: p.source,
                    items: p.items,
                })?)
            }
            Abort => Ok(Update::Notice("已取消，未收录".into())),
            ExportNote {
                id,
                version,
                target,
            } => {
                self.library.ensure_ready()?;
                safe_source(Path::new(&target))?;
                let text = self.kb.export_markdown(id, version)?;
                self.files.save_as(Path::new(&target), &text)?;
                Ok(Update::Notice("已导出 Markdown".into()))
            }
            _ => bail!("未知插件操作"),
        }
    }
}

fn proposed_note(title: String, text: String, private_first: bool) -> kb::Draft {
    // Markdown proposals carry their file name. Untitled clipboard
    // content must not be attributed to the file workspace.
    let from_clipboard = title.trim().is_empty();
    let private = private_first || kb::sensitive(&text) || kb::sensitive(&title);
    let title = if from_clipboard {
        if private {
            "私密剪贴板收录".to_owned()
        } else {
            text.lines()
                .map(str::trim)
                .find(|s| !s.is_empty())
                .unwrap_or("剪贴板")
                .chars()
                .take(55)
                .collect()
        }
    } else {
        title
    };
    kb::Draft {
        title,
        body: text,
        category: if from_clipboard {
            "快速收录"
        } else {
            "工作区"
        }
        .into(),
        tags: if from_clipboard {
            vec!["来源:剪贴板".into()]
        } else {
            vec![]
        },
        private,
        ..Default::default()
    }
}

#[test]
fn proposals_keep_their_source_and_protect_sensitive_titles() {
    let plain = proposed_note(String::new(), "\nfirst\nsecond".into(), false);
    assert_eq!(plain.category, "快速收录");
    assert_eq!(plain.title, "first");
    assert_eq!(plain.tags, vec!["来源:剪贴板"]);
    let sensitive = proposed_note(String::new(), "password=synthetic-test".into(), false);
    assert!(sensitive.private && !sensitive.title.contains("synthetic"));
    let external = proposed_note("note.md".into(), "body".into(), true);
    assert!(external.private);
    assert_eq!(external.category, "工作区");
    assert_eq!(external.title, "note.md");
}
