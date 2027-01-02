use super::*;
#[test]
fn trial_uses_unsaved_policy_without_jobs_or_writes() -> Result<()> {
    let mut f = Fixture::new()?;
    f.write("case", "把通知上限改为十条。")?;
    f.enable(Kind::Claude)?;
    f.library.portable_library()?;
    f.runtime.library_home = f.store.clone();
    let db = rusqlite::Connection::open(f.store.join("knowledge.sqlite3"))?;
    let state = || -> Result<_> {
        Ok((
            db.query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0))?,
            fs::read_dir(&f.store)?.count(),
        ))
    };
    let before = state()?;
    let p = dj_studio::processing::Policy {
        recipe: Some(dj_studio::processing::Recipe::Conversation),
        ask_ai: true,
        ..Default::default()
    };
    let summary = f.runtime.trial(&f.item(), "工作", p, &f.model)?;
    assert!(summary.contains("提炼请求") && summary.contains("实际请求 0"));
    assert!(!summary.contains("HIDDEN"));
    f.runtime.private_first = true;
    assert!(f
        .runtime
        .trial(&f.item(), "工作", p, &f.model)?
        .contains("私密"));
    assert!(f
        .runtime
        .trial(
            &f.item(),
            "工作",
            dj_studio::processing::Policy { rev: 1, ..p },
            &f.model
        )
        .is_err());
    assert!(f.model.calls.is_empty() && f.runtime.job.is_none());
    assert_eq!(before, state()?);
    Ok(())
}
#[test]
fn conversation_template_requires_manual_review() -> Result<()> {
    let mut f = Fixture::new()?;
    f.write("case", "把通知上限改为十条。")?;
    f.enable(Kind::Claude)?;
    f.runtime.library_home = f.store.clone();
    f.library.portable_library()?;
    let mut db = rusqlite::Connection::open(f.store.join("knowledge.sqlite3"))?;
    super::super::processing::save(
        &mut db,
        "工作",
        dj_studio::processing::Policy {
            recipe: Some(dj_studio::processing::Recipe::Conversation),
            ..Default::default()
        },
    )?;
    let rev = super::super::processing::policy(&db, "工作")?.rev;
    let op = |item, mode| Op::Distill {
        token: 1,
        item,
        space: "工作".into(),
        rev,
        consent: if mode == Mode::Local {
            None
        } else {
            Some("model".into())
        },
        mode,
    };
    let _ = f.act(op(f.item(), Mode::Auto));
    let _ = f.act(op(f.item(), Mode::Manual));
    assert!(f.model.calls.is_empty());
    f.act(op(f.item(), Mode::Local))?;
    let review = f.review()?;
    assert!(!review.claims[1].eligible());
    f.act(Op::Publish {
        item: f.item(),
        claims: vec![review.claims[0].id.clone()],
        private: false,
    })?;
    assert_eq!(db.query_row("SELECT count(*) FROM entries e JOIN revisions r ON e.id=r.id WHERE e.review AND e.published IS NULL AND r.category LIKE '工作/%'",[],|r|r.get::<_,usize>(0))?,1);
    let id = db.query_row("SELECT id FROM entries", [], |r| r.get::<_, i64>(0))?;
    f.library.handle(kb::Op::Change {
        id,
        action: kb::Action::Publish,
    })?;
    // A later correction is a disagreement while the original evidence exists.
    {
        use std::io::Write;
        let mut file = fs::OpenOptions::new()
            .append(true)
            .open(f.dir.join("projects/workspace/case.jsonl"))?;
        writeln!(
            file,
            "{}",
            json!({"sessionId":"case","type":"user","message":{"role":"user","content":"更正：把通知上限改为二十条。"}})
        )?;
        writeln!(
            file,
            "{}",
            json!({"sessionId":"case","type":"assistant","message":{"role":"assistant","content":"保留新的限制。"}})
        )?;
    }
    f.act(Op::Scan)?;
    f.act(op(f.item(), Mode::Local))?;
    assert!(!f.review()?.previous[0].suspended);
    assert!(
        !f.library
            .handle(kb::Op::Open { id })?
            .selected
            .unwrap()
            .paused
    );
    f.write("case", "必须另设通知白名单，限制通知范围。")?;
    f.act(Op::Scan)?;
    f.act(op(f.item(), Mode::Local))?;
    assert!(
        f.review()?.previous[0].suspended,
        "已删除的会话证据不能继续支撑已发布知识"
    );
    assert!(
        f.library
            .handle(kb::Op::Open { id })?
            .selected
            .unwrap()
            .paused
    );
    Ok(())
}
#[test]
fn conversation_policy_revoked_during_analysis_stops_before_first_send() -> Result<()> {
    use super::super::processing::{policy, save};
    let mut f = Fixture::new()?;
    f.write("case", "把通知上限改为十条。")?;
    f.enable(Kind::Claude)?;
    f.runtime.library_home = f.store.clone();
    f.library.portable_library()?;
    let mut db = rusqlite::Connection::open(f.store.join("knowledge.sqlite3"))?;
    save(
        &mut db,
        "工作",
        dj_studio::processing::Policy {
            recipe: Some(dj_studio::processing::Recipe::Conversation),
            ask_ai: true,
            ..Default::default()
        },
    )?;
    let mut p = policy(&db, "工作")?;
    let op = Op::Distill {
        token: 1,
        item: f.item(),
        mode: Mode::Manual,
        space: "工作".into(),
        rev: p.rev,
        consent: Some("model".into()),
    };
    let pending = f.runtime.run(&f.store, &mut f.library, &mut f.model, op)?;
    let nonce = pending.progress.context("应进入逐次授权队列")?.nonce;
    p.ask_ai = false;
    save(&mut db, "工作", p)?;
    let response = f
        .runtime
        .run(&f.store, &mut f.library, &mut f.model, Op::Next(nonce));
    assert!(response.is_err() || response.unwrap().failed);
    assert!(f.model.calls.is_empty());
    Ok(())
}
use serde_json::json;
use std::fs;
struct Fixture {
    _root: tempfile::TempDir,
    store: PathBuf,
    dir: PathBuf,
    runtime: Runtime,
    library: dj_knowledge::Knowledge,
    view: View,
    model: Sim,
}
#[derive(Default)]
struct Sim {
    calls: Vec<String>,
    token: String,
    invalid: bool,
}
impl Model for Sim {
    fn config(&self) -> Option<(String, String)> {
        Some(("test".into(), self.token.clone()))
    }
    fn chat(&mut self, prompt: &str) -> Result<String> {
        self.calls.push(prompt.into());
        if self.invalid {
            return Ok("{}".into());
        }
        Ok(if prompt.contains("candidateId") {
            json!({"reviews":[{"candidateId":"c1","verdict":"supported","reason":"有明确决策"}]})
        } else if prompt.contains("draftId") {
            json!({"claims":[{"kind":"decision","text":"把通知上限改为十条。","sourceIds":["d1","d2"]}]})
        } else {
            json!({"claims":[{"kind":"decision","text":"把通知上限改为十条。","evidenceIds":["e0"]},{"kind":"decision","text":"通知上限定为十条。","evidenceIds":["e0"]}]})
        }.to_string())
    }
}
impl Fixture {
    fn new() -> Result<Self> {
        let root = tempfile::tempdir()?;
        let store = root.path().join("profile");
        let dir = root.path().join("external");
        fs::create_dir_all(dir.join("projects").join("workspace"))?;
        Ok(Self {
            _root: root,
            library: dj_knowledge::Knowledge::open(&store)?,
            store,
            dir,
            view: View::default(),
            runtime: Runtime::default(),
            model: Sim {
                token: "model".into(),
                ..Default::default()
            },
        })
    }
    fn write(&self, id: &str, msg: &str) -> Result<()> {
        fs::write(
            self.dir
                .join("projects/workspace")
                .join(format!("{id}.jsonl")),
            format!(
                "{}\n{}\n",
                json!({"sessionId":id,"type":"user","timestamp":"2026-01-02T12:00:00Z","message":{"role":"user","content":msg}}),
                json!({"sessionId":id,"type":"assistant","message":{"role":"assistant","content":[{"type":"thinking","text":"HIDDEN"},{"type":"text","text":"方案按批次处理。会保留余量。"}],"stop_reason":"end_turn"}})
            ),
        )?;
        Ok(())
    }
    fn act(&mut self, op: Op) -> Result<()> {
        self.view = self
            .runtime
            .run(&self.store, &mut self.library, &mut self.model, op)?;
        while let Some(p) = &self.view.progress {
            self.view = self.runtime.run(
                &self.store,
                &mut self.library,
                &mut self.model,
                Op::Next(p.nonce),
            )?;
        }
        Ok(())
    }
    fn enable(&mut self, kind: Kind) -> Result<()> {
        self.act(Op::Root(kind, Some(self.dir.display().to_string())))
    }
    fn item(&self) -> Ref {
        self.view.tasks[0].id.clone()
    }
    fn parse(&mut self, mode: Mode) -> Result<()> {
        self.act(Op::Parse {
            item: self.item(),
            mode,
            docs: false,
            consent: if mode == Mode::Local {
                None
            } else {
                Some("model".into())
            },
        })
    }
    fn review(&mut self) -> Result<Review> {
        self.act(Op::Review(self.item()))?;
        self.view.review.clone().context("missing review")
    }
}
#[test]
fn isolated_default_no_scan_or_model_and_protected_root_denied() -> Result<()> {
    let mut f = Fixture::new()?;
    f.act(Op::Refresh)?;
    assert!(
        f.view.settings.enabled.is_empty() && f.view.tasks.is_empty() && f.model.calls.is_empty()
    );
    assert!(f.view.settings.auto && f.view.last_scan == 0);
    assert!(f
        .act(Op::Root(
            Kind::Claude,
            Some(f.dir.join("doujiao").display().to_string())
        ))
        .is_err());
    Ok(())
}
#[test]
fn ignore_revision_restore_scan_and_stale_approval() -> Result<()> {
    let mut f = Fixture::new()?;
    f.write("test", "把通知上限改为十条。")?;
    f.enable(Kind::Claude)?;
    let id = f.item();
    f.act(Op::Ignore(id.clone(), Ignore::Revision))?;
    assert_eq!(f.view.tasks[0].state, State::Ignored);
    f.act(Op::Ignore(id.clone(), Ignore::Restore))?;
    f.parse(Mode::Local)?;
    let review = f.review()?;
    assert!(review.claims[0].eligible() && !review.claims[1].eligible());
    assert!(!serde_json::to_string(&review)?.contains("HIDDEN"));
    f.write("test", "把通知上限改为二十条。")?;
    let _ = f.act(Op::Publish {
        item: id.clone(),
        claims: vec![review.claims[0].id.clone()],
        private: false,
    });
    assert_eq!(
        f.library
            .handle(kb::Op::List {
                filter: kb::Filter::All,
                query: String::new(),
                offset: 0
            })?
            .total,
        0
    );
    f.act(Op::Scan)?;
    assert_ne!(f.item(), id);
    assert_eq!(f.view.tasks[0].state, State::Updated);
    assert!(f.model.calls.is_empty());
    Ok(())
}
#[test]
fn rejects_sensitive_external_content_and_nonprivate_approval() -> Result<()> {
    let mut f = Fixture::new()?;
    f.write(
        "private",
        "必须保留原始内容。\npassword=secr3tVALUE\n<analysis>hidden</analysis>",
    )?;
    f.enable(Kind::Claude)?;
    let _ = f.parse(Mode::Auto);
    assert!(f.model.calls.is_empty());
    f.parse(Mode::Local)?;
    let r = f.review()?;
    assert!(r.private_only);
    assert!(!serde_json::to_string(&f.view)?.contains("secr3tVALUE"));
    let op = Op::Publish {
        item: f.item(),
        claims: vec![r.claims[0].id.clone()],
        private: false,
    };
    assert!(f.act(op).is_err());
    Ok(())
}
#[test]
fn auto_review_is_private_undoable_and_not_automatically_restored() -> Result<()> {
    let mut f = Fixture::new()?;
    f.write("case", "把通知上限改为十条。")?;
    f.enable(Kind::Claude)?;
    f.model.token = "changed".into();
    let _ = f.parse(Mode::Auto);
    assert!(f.model.calls.is_empty());
    f.model.token = "model".into();
    f.parse(Mode::Auto)?;
    assert_eq!(f.view.tasks[0].automatic, 1);
    assert_eq!(f.model.calls.len(), 3);
    let note = f
        .library
        .handle(kb::Op::List {
            filter: kb::Filter::Private,
            query: String::new(),
            offset: 0,
        })?
        .cards
        .pop()
        .unwrap();
    assert!(note.private && !note.review && note.published.is_none());
    assert!(f
        .model
        .calls
        .iter()
        .all(|p| !p.contains("HIDDEN") && !p.contains("workspace")));
    f.act(Op::Undo(f.item()))?;
    assert_eq!(f.view.tasks[0].state, State::Review);
    assert!(
        f.library
            .handle(kb::Op::Open { id: note.id })?
            .selected
            .unwrap()
            .archived
    );
    f.parse(Mode::Auto)?;
    assert_eq!(f.view.tasks[0].automatic, 0);
    assert_eq!(f.view.tasks[0].state, State::Review);
    Ok(())
}
#[test]
fn summary_can_reprocess_and_failed_reanalysis_keeps_previous() -> Result<()> {
    let mut f = Fixture::new()?;
    f.write("case", "把通知上限改为十条。")?;
    f.enable(Kind::Claude)?;
    f.parse(Mode::Summary)?;
    assert_eq!(f.view.tasks[0].state, State::Done);
    assert_eq!(f.view.tasks[0].published, 0);
    f.model.invalid = true;
    let _ = f.parse(Mode::Manual);
    assert_eq!(f.review()?.claims.len(), 1);
    f.model.invalid = false;
    f.parse(Mode::Manual)?;
    let r = f.review()?;
    f.act(Op::Publish {
        item: f.item(),
        claims: vec![r.claims[0].id.clone()],
        private: false,
    })?;
    assert_eq!(f.view.tasks[0].published, 1);
    assert_eq!(
        f.library
            .handle(kb::Op::List {
                filter: kb::Filter::Published,
                query: String::new(),
                offset: 0
            })?
            .total,
        1
    );
    Ok(())
}

#[test]
fn codex_rollout_ignores_commentary_and_keeps_only_test_counts() -> Result<()> {
    let mut f = Fixture::new()?;
    let folder = f.dir.join("archived_sessions");
    fs::create_dir_all(&folder)?;
    let id = "12345678-1234-1234-1234-123456789012";
    let lines = [
        json!({"type":"session_meta","payload":{"id":id,"cwd":"C:/work/x"}}),
        json!({"type":"event_msg","payload":{"type":"user_message","message":"请把通知上限改为十条。"}}),
        json!({"type":"event_msg","payload":{"type":"exec_command_end","status":"completed","exit_code":0,"aggregated_output":"32 passed, 0 failed\nHIDDEN"}}),
        json!({"type":"response_item","payload":{"type":"message","role":"assistant","phase":"commentary","content":[{"type":"output_text","text":"HIDDEN"}]}}),
        json!({"type":"event_msg","payload":{"type":"task_complete","last_agent_message":"这是最终答复。"}}),
    ];
    fs::write(
        folder.join(format!("rollout-{id}.jsonl")),
        lines
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n"),
    )?;
    f.enable(Kind::Codex)?;
    assert!(f.view.tasks[0].archived);
    f.parse(Mode::Local)?;
    let review = f.review()?;
    assert_eq!(review.claims.len(), 3);
    assert_eq!(review.claims[1].kind, "fact");
    assert!(!serde_json::to_string(&review)?.contains("HIDDEN"));
    Ok(())
}
#[test]
fn antigravity_truncated_fallback_to_complete_transcript() -> Result<()> {
    let mut f = Fixture::new()?;
    let folder = f.dir.join("brain/main/.system_generated/logs");
    fs::create_dir_all(&folder)?;
    fs::write(
        folder.join("transcript.jsonl"),
        r#"{"step_type":"user_input","content":"隐藏","truncated":true}"#,
    )?;
    fs::write(
        folder.join("transcript_full.jsonl"),
        r#"{"step_type":"user_input","content":"必须使用独立存储。"}
{"step_type":"planner_response","content":"已标注独立存储。"}"#,
    )?;
    f.enable(Kind::Antigravity)?;
    f.parse(Mode::Local)?;
    assert_eq!(f.review()?.claims[0].text, "必须使用独立存储。");
    Ok(())
}
#[test]
fn chatgpt_selects_only_exported_current_branch() -> Result<()> {
    let mut f = Fixture::new()?;
    fs::write(f.dir.join("conversations.json"),json!([{"conversation_id":"exported","title":"选择分支","current_node":"c","mapping":{
        "a":{"message":{"author":{"role":"user"},"content":{"content_type":"text","parts":["必须使用独立存储。"]}}},
        "b":{"parent":"a","message":{"author":{"role":"assistant"},"content":{"content_type":"text","parts":["HIDDEN"]}}},
        "c":{"parent":"a","message":{"author":{"role":"assistant"},"content":{"content_type":"text","parts":["这是当前分支。"]}}}
    }}]).to_string())?;
    f.enable(Kind::ChatGpt)?;
    f.parse(Mode::Local)?;
    let r = f.review()?;
    assert_eq!(r.claims.len(), 2);
    assert!(!serde_json::to_string(&r)?.contains("HIDDEN"));
    Ok(())
}
#[test]
fn zcode_readonly_database_filters_runtime_parts() -> Result<()> {
    let mut f = Fixture::new()?;
    let folder = f.dir.join("cli/db");
    fs::create_dir_all(&folder)?;
    let db = rusqlite::Connection::open(folder.join("db.sqlite"))?;
    db.execute_batch(r#"CREATE TABLE session(id TEXT,title TEXT,directory TEXT,time_updated INTEGER);
    INSERT INTO session VALUES('s','会话','C:/work/x',1712457260000);
    CREATE TABLE message(id TEXT,session_id TEXT,data TEXT);
    INSERT INTO message VALUES('a','s','{"role":"user"}'),('b','s','{"role":"assistant","finish":"stop"}');
    CREATE TABLE part(id TEXT,session_id TEXT,message_id TEXT,data TEXT);
    INSERT INTO part VALUES('1','s','a','{"type":"text","text":"必须使用独立存储。"}'),('2','s','b','{"type":"text","text":"HIDDEN","semantics":{"origin":"agent_runtime"}}'),('3','s','b','{"type":"text","text":"这是明确答复。"}');"#)?;
    drop(db);
    f.enable(Kind::ZCode)?;
    f.parse(Mode::Local)?;
    let r = f.review()?;
    assert_eq!(r.claims.len(), 2);
    assert!(!serde_json::to_string(&r)?.contains("HIDDEN"));
    assert_eq!(fs::read_dir(&folder)?.count(), 1);
    Ok(())
}

#[test]
fn abort_after_verify_stops_before_auto_write() -> Result<()> {
    let mut f = Fixture::new()?;
    f.write("case", "把通知上限改为十条。")?;
    f.enable(Kind::Claude)?;
    let item = f.item();
    let mut op = Op::Parse {
        item,
        mode: Mode::Auto,
        docs: false,
        consent: Some("model".into()),
    };
    loop {
        let v = f.runtime.run(&f.store, &mut f.library, &mut f.model, op)?;
        let progress = v.progress.context("没有提交前的取消窗口")?;
        if progress.request == 3 {
            f.act(Op::Cancel(progress.nonce))?;
            break;
        }
        op = Op::Next(progress.nonce)
    }
    assert_eq!(f.view.tasks[0].state, State::New);
    assert_eq!(
        f.library
            .handle(kb::Op::List {
                filter: kb::Filter::All,
                query: String::new(),
                offset: 0
            })?
            .total,
        0
    );
    Ok(())
}
#[test]
fn correction_suspends_old_entry_and_append_does_not_reopen_ignored_candidates() -> Result<()> {
    use std::io::Write;
    let mut f = Fixture::new()?;
    f.write("case", "把通知上限改为十条。\n必须另设通知白名单。")?;
    f.enable(Kind::Claude)?;
    f.parse(Mode::Local)?;
    let claim = f.review()?.claims[0].id.clone();
    f.act(Op::Publish {
        item: f.item(),
        claims: vec![claim],
        private: false,
    })?;
    let mut file = fs::OpenOptions::new()
        .append(true)
        .open(f.dir.join("projects/workspace/case.jsonl"))?;
    writeln!(
        file,
        "{}",
        json!({"sessionId":"case","type":"user","message":{"role":"user","content":"更正：把通知上限改为二十条。"}})
    )?;
    writeln!(
        file,
        "{}",
        json!({"sessionId":"case","type":"assistant","message":{"role":"assistant","content":"保留新的限制。"}})
    )?;
    drop(file);
    f.act(Op::Scan)?;
    f.parse(Mode::Local)?;
    let r = f.review()?;
    assert_eq!(r.previous.len(), 1);
    assert!(r.previous[0].suspended);
    assert!(r.claims.iter().all(|c| !c.text.contains("白名单")));
    assert_eq!(
        f.library
            .handle(kb::Op::List {
                filter: kb::Filter::Paused,
                query: String::new(),
                offset: 0
            })?
            .total,
        1
    );
    Ok(())
}
#[test]
fn documents_only_read_on_explicit_opt_in_and_hash_checked_at_publish() -> Result<()> {
    let mut f = Fixture::new()?;
    let design = f.dir.join("docs/design");
    fs::create_dir_all(&design)?;
    let linked = design.join("linked.md");
    fs::write(&linked, "独立路由证据是合成文本。")?;
    fs::write(design.join("not-linked.md"), "NEVER_SEND")?;
    let records = [
        json!({"type":"user","cwd":f.dir,"message":{"content":"把通知上限改为十条。"}}),
        json!({"type":"assistant","message":{"content":format!("方案说明。见 [文档]({})。",linked.display())}}),
    ];
    fs::write(
        f.dir.join("projects/workspace/doc.jsonl"),
        records
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n"),
    )?;
    f.enable(Kind::Claude)?;
    f.parse(Mode::Summary)?;
    assert!(!f.model.calls.iter().any(|p| p.contains("独立路由")));
    f.model.calls.clear();
    f.act(Op::Parse {
        item: f.item(),
        mode: Mode::Manual,
        docs: true,
        consent: Some("model".into()),
    })?;
    assert!(f.model.calls.iter().any(|p| p.contains("独立路由")));
    assert!(f
        .model
        .calls
        .iter()
        .all(|p| !p.contains("NEVER_SEND") && !p.contains(&f.dir.display().to_string())));
    let claim = f.review()?.claims[0].id.clone();
    fs::write(linked, "设计文档版本已变化。")?;
    assert!(f
        .act(Op::Publish {
            item: f.item(),
            claims: vec![claim],
            private: false
        })
        .is_err());
    Ok(())
}
#[test]
fn no_external_paths_scripts_or_private_blocks_in_prompt() -> Result<()> {
    let mut f = Fixture::new()?;
    f.write("private","把通知上限改为十条。\n<analysis>\n必须采用HIDDEN。\n</analysis>\nＳＥＬＥＣＴ * FROM HIDDEN;\n```sh\n必须执行HIDDEN。\n```\n我的邮箱是 a@example.org。\nＨＴＴＰＳ：／／internal.example.com/HIDDEN\n【提问】在哪里保存配置？")?;
    f.enable(Kind::Claude)?;
    f.parse(Mode::Summary)?;
    assert!(!f.model.calls.is_empty());
    let s = serde_json::to_string(&f.review()?)?;
    assert!(!s.contains("HIDDEN") && !s.contains("@example"));
    assert!(f
        .model
        .calls
        .iter()
        .all(|s| !s.contains("HIDDEN") && !s.contains("@example")));
    Ok(())
}
#[test]
fn split_large_scan_never_exceeds_owner_frame() -> Result<()> {
    let mut f = Fixture::new()?;
    f.act(Op::Refresh)?;
    f.runtime.index.settings.enabled.push(Kind::Claude);
    f.runtime.index.settings.auto = false;
    for i in 0..16_000 {
        let id = Ref {
            key: digest(&i),
            revision: 1,
        };
        let task = Task {
            kind: Kind::Claude,
            title: "描述".repeat(120),
            id: id.clone(),
            ..Default::default()
        };
        f.runtime.items.insert(
            id.key,
            Header {
                task,
                ..Default::default()
            },
        );
    }
    f.act(Op::Refresh)?;
    let filtered = serde_json::to_vec(&f.view)?;
    assert!(
        filtered.len() + 4096 < dj_studio::FRAME_LIMIT,
        "会话清单必须分段返回"
    );
    let mut total = f.view.tasks.len();
    while let Some(nonce) = f.view.more {
        f.act(Op::More(nonce))?;
        assert!(f.view.tail);
        total += f.view.tasks.len();
    }
    assert_eq!(total, 16_000);
    Ok(())
}

#[test]
fn compatibility_tags_fences_and_multiline_sql_stay_hidden() {
    let input = "可见。\n＜analysis＞\n不可见推理。\n＜／analysis＞\n｀｀｀sh\n不可见代码。\n｀｀｀\nＳＥＬＥＣＴ id\n不可见语句；\n结束。";
    assert_eq!(privacy::metadata(input).0, "可见。 结束。");
}

#[test]
fn codex_state_and_history_are_combined_and_read_only() -> Result<()> {
    let mut f = Fixture::new()?;
    let state = f.dir.join("state_5.sqlite");
    let history = f.dir.join("thread_history_2.sqlite");
    rusqlite::Connection::open(&state)?.execute_batch(r#"CREATE TABLE threads(id TEXT,title TEXT,cwd TEXT,archived INTEGER,parent_thread_id TEXT,updated_at INTEGER);
    INSERT INTO threads VALUES ('s','本地会话','C:/work/demo',1,'p',1712457260);"#)?;
    rusqlite::Connection::open(&history)?.execute_batch(r#"CREATE TABLE thread_items(thread_id TEXT,item_id TEXT,item_type TEXT,item_json TEXT,rollout_ordinal INTEGER,updated_at_ordinal INTEGER);
    INSERT INTO thread_items VALUES ('s','d','agentMessage','{"phase":"final_answer","text":"方案按批次处理。"}',4,4),('s','c','reasoning','{"text":"HIDDEN"}',3,3),('s','b','agentMessage','{"phase":"commentary","text":"HIDDEN"}',2,2),('s','a','userMessage','{"content":[{"type":"text","text":"必须使用独立存储。"}]}',1,1);
    CREATE TABLE thread_turns(thread_id TEXT,status TEXT,started_at INTEGER);
    INSERT INTO thread_turns VALUES('s','completed',1712457260);"#)?;
    let original = [fs::read(&state)?, fs::read(&history)?];
    f.enable(Kind::Codex)?;
    let t = &f.view.tasks[0];
    assert!(t.archived && !t.parent.is_empty());
    assert_eq!(t.project, "demo");
    f.parse(Mode::Local)?;
    let r = f.review()?;
    assert_eq!(r.claims.len(), 2);
    assert!(!serde_json::to_string(&r)?.contains("HIDDEN"));
    assert_eq!(original, [fs::read(&state)?, fs::read(&history)?]);
    assert_eq!(fs::read_dir(&f.dir)?.count(), 3);
    Ok(())
}

#[test]
fn chatgpt_zip_import_is_selective_and_never_extracts_members() -> Result<()> {
    use std::io::Write;
    let mut f = Fixture::new()?;
    let file = f.dir.join("upload.zip");
    let mut zip = zip::ZipWriter::new(fs::File::create(&file)?);
    for path in [
        "attachments/avatar.png",
        "../conversations.json",
        "export/conversations-1.json",
    ] {
        zip.start_file(path, zip::write::SimpleFileOptions::default())?;
        let conversation = json!([{"conversation_id":if path.starts_with("export"){"exported"}else{"blocked"},"title":"压缩导出","mapping":{
            "a":{"message":{"author":{"role":"user"},"content":{"content_type":"text","parts":["必须使用独立存储。"]}}},
            "b":{"parent":"a","message":{"author":{"role":"assistant"},"content":{"content_type":"text","parts":["当前分支明确答复。"]}}}
        }}]);
        zip.write_all(conversation.to_string().as_bytes())?;
    }
    drop(zip.finish()?);
    f.act(Op::Root(Kind::ChatGpt, Some(file.display().to_string())))?;
    assert_eq!(f.view.tasks.len(), 1);
    f.parse(Mode::Local)?;
    assert_eq!(f.review()?.claims.len(), 2);
    assert_eq!(fs::read_dir(&f.dir)?.count(), 2);
    assert!(!f.dir.parent().unwrap().join("conversations.json").exists());
    Ok(())
}

#[test]
fn tray_scan_uses_existing_sources_without_a_model_or_window() -> Result<()> {
    let f = Fixture::new()?;
    let base = f
        .store
        .join("agents-v2")
        .join(digest(&f.store.to_string_lossy().to_lowercase()));
    let mut runtime = Runtime::default();
    runtime.load(&base)?;
    runtime.configure(Op::Root(Kind::Claude, Some(f.dir.display().to_string())))?;
    drop(runtime);
    f.write("session-timer", "新增会话")?;
    let mut bg = Background::default();
    bg.scan(&f.store)?;
    assert_eq!(bg.0.items.len(), 1);
    bg.0.configure(Op::Auto(false))?;
    f.write("session-disabled", "暂停发现")?;
    bg.0.last = None;
    bg.scan(&f.store)?;
    assert_eq!(bg.0.items.len(), 1);
    Ok(())
}

#[test]
fn guard_resets_per_message_and_preserves_bare_extension_prose() -> Result<()> {
    let mut f = Fixture::new()?;
    let lines = [
        json!({"sessionId":"leak","type":"user","timestamp":"2026-01-02T12:00:00Z","message":{"role":"user","content":"先看 unclosed\n```sh\necho secret_block"}}),
        json!({"sessionId":"leak","type":"user","timestamp":"2026-01-02T12:01:00Z","message":{"role":"user","content":"Select config.rs 和 main.go 都需要保留说明。\nUpdate main.py 只是普通描述。"}}),
        json!({"sessionId":"leak","type":"assistant","timestamp":"2026-01-02T12:02:00Z","message":{"role":"assistant","content":"已记录 config.rs 和 schema.sql 的文档位置。"}}),
    ];
    fs::write(
        f.dir.join("projects/workspace/leak.jsonl"),
        lines
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n"),
    )?;
    f.enable(Kind::Claude)?;
    let src = f.runtime.sources.values().next().unwrap();
    let mat = privacy::prepare(src, "salt", false)?;
    assert!(
        mat.evidence.iter().any(|e| e.text.contains("config.rs") && e.text.contains("main.go")),
        "unclosed fence or bare extension wiped prose: {:?}",
        mat.evidence.iter().map(|e| &e.text).collect::<Vec<_>>()
    );
    assert!(
        mat.evidence.iter().any(|e| e.text.contains("Update main.py")),
        "prose verb followed by extension wiped"
    );
    assert!(mat.warnings.iter().any(|w| w.contains("代码块")), "{:?}", mat.warnings);
    Ok(())
}

#[test]
fn claims_distinguish_requests_normalize_polarity_and_allow_confirmed_past_tense() {
    assert!(claims::decision("请增加导出按钮").is_none());
    assert!(claims::decision("please add retry button").is_none());
    assert!(claims::decision("请把通知上限改为十条").is_some());
    let a = Claim {
        id: "a".into(),
        kind: "decision".into(),
        text: "禁止使用 Redis".into(),
        evidence: vec![Evidence {
            id: "e1".into(),
            role: "user".into(),
            text: "禁止使用 Redis".into(),
            at: 1,
        }],
        ..Default::default()
    };
    let b = Claim {
        id: "b".into(),
        kind: "decision".into(),
        text: "允许使用 Redis".into(),
        evidence: vec![Evidence {
            id: "e2".into(),
            role: "user".into(),
            text: "允许使用 Redis".into(),
            at: 2,
        }],
        ..Default::default()
    };
    assert!(claims::conflict(&a, &b));

    let mut mat = privacy::Material::default();
    let e_pass = Evidence {
        id: "p1".into(),
        role: "tool".into(),
        text: "通过 12 项测试".into(),
        at: 1,
    };
    let e_fail = Evidence {
        id: "p2".into(),
        role: "tool".into(),
        text: "退出码 1".into(),
        at: 2,
    };
    mat.evidence.push(e_pass.clone());
    mat.evidence.push(e_fail.clone());
    mat.failed.insert("p2".into());
    let fact = claims::recheck(
        vec![Claim {
            id: "f1".into(),
            kind: "fact".into(),
            text: "通过 12 项测试".into(),
            evidence: vec![e_pass],
            ..Default::default()
        }],
        &mat,
    );
    assert!(!fact[0].blocked.is_empty(), "Chinese test result should be countered by later failure");

    // Multi-sentence selection exceeds legacy 12-sentence / 2400-char limit.
    let mut big = privacy::Material::default();
    for i in 0..20 {
        big.evidence.push(Evidence {
            id: format!("m{i}"),
            role: "user".into(),
            text: format!(
                "必须保留第 {i} 项方案约束和边界说明。决定采用第 {i} 批验证策略防止回归问题发生。"
            ),
            at: i as i64,
        });
    }
    let w = claims::Workflow::new(&big, 0);
    assert!(w.progress.parts >= 1);
    let picked = claims::selected(&big, 0);
    assert!(picked.len() > 12, "expected >12 sentences, got {}", picked.len());

    // Confirmed past-tense wording is allowed when user/tool evidence backs it.
    let ev = vec![Evidence {
        id: "u1".into(),
        role: "user".into(),
        text: "已修复缓存失效问题，测试通过".into(),
        at: 1,
    }];
    assert!(
        claims::approved_draft(
            &json!({"kind":"decision","text":"已修复缓存失效问题。"}),
            ev
        )
        .is_some()
    );
}

#[test]
fn transcripts_keep_unclosed_request_completed_prefix_and_latest_leaf() -> Result<()> {
    let mut f = Fixture::new()?;
    let ag = f.dir.join("brain/s1/.system_generated/logs");
    fs::create_dir_all(&ag)?;
    fs::write(
        ag.join("transcript.jsonl"),
        concat!(
            "{\"step_type\":\"user_input\",\"content\":\"<USER_REQUEST>必须保留完整前缀。\"}\n",
            "{\"step_type\":\"run_command\",\"status\":\"completed\",\"exit_code\":0,\"output\":\"3 passed, add rollback button\"}\n",
            "{\"step_type\":\"planner_response\",\"content\":\"说明文本中提到 [truncated] 不算截断。\"}\n",
            "{\"step_type\":\"user_input\",\"content\":\"最后一轮尚未回复\"}\n"
        ),
    )?;
    f.enable(Kind::Antigravity)?;
    f.parse(Mode::Local)?;
    let r = f.review()?;
    assert!(r.claims.iter().any(|c| c.text.contains("必须保留完整前缀")), "{:?}", r.claims);
    assert!(r.claims.iter().any(|c| c.kind == "fact" && c.blocked.is_empty()), "{:?}", r.claims);

    // Multi-leaf ChatGPT export selects latest leaf by create_time.
    let mut f2 = Fixture::new()?;
    fs::write(
        f2.dir.join("conversations.json"),
        json!([{
            "conversation_id":"multi",
            "title":"多分支",
            "mapping":{
                "root":{"message":{"author":{"role":"user"},"create_time":10,"content":{"content_type":"text","parts":["必须选择最新分支。"]}}},
                "old":{"parent":"root","message":{"author":{"role":"assistant"},"create_time":20,"content":{"content_type":"text","parts":["旧分支"]}}},
                "new":{"parent":"root","message":{"author":{"role":"assistant"},"create_time":30,"content":{"content_type":"text","parts":["新分支"]}}}
            }
        }])
        .to_string(),
    )?;
    fs::write(f2.dir.join("conversations-1.json"), "{broken json")?;
    f2.enable(Kind::ChatGpt)?;
    assert!(f2.view.warnings.iter().any(|w| w.contains("conversations-1.json")), "{:?}", f2.view.warnings);
    f2.parse(Mode::Local)?;
    let r2 = f2.review()?;
    assert!(r2.claims.iter().any(|c| c.text.contains("新分支")) && !r2.claims.iter().any(|c| c.text.contains("旧分支")), "{:?}", r2.claims);
    Ok(())
}

#[test]
fn refresh_preserves_active_job() -> Result<()> {
    let mut f = Fixture::new()?;
    f.write("job", "把通知上限改为十条。")?;
    f.enable(Kind::Claude)?;
    let item = f.item();
    let v = f.runtime.run(
        &f.store,
        &mut f.library,
        &mut f.model,
        Op::Parse {
            item,
            mode: Mode::Manual,
            docs: false,
            consent: Some("model".into()),
        },
    )?;
    assert!(v.progress.is_some());
    let refreshed = f.runtime.run(&f.store, &mut f.library, &mut f.model, Op::Refresh)?;
    assert!(refreshed.progress.is_some());
    assert!(refreshed.notice.contains("进行中"));
    Ok(())
}
