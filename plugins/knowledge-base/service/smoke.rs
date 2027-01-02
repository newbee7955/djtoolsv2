use super::*;
use dj_studio::kb::{Action, Filter};
fn knowledge(s: &mut Studio, op: Note) -> Result<kb::View> {
    let Update::Knowledge(v) = s.apply(Op::Knowledge(op))? else {
        bail!("missing library")
    };
    Ok(*v)
}
pub fn check(dir: &Path, key: VerifyingKey) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("test-profile");
    let new = || Studio::new(&root, "acceptance", &dir.join("bundled"), key);
    std::fs::create_dir_all(&root)?;
    Studio::prepare(&root, &dir.join("bundled"), &key)?;
    let mut s = new()?;

    let path = "阶段测试.md".to_owned();
    let text = "# 测试\n豆角天蓝标记 与 Android".to_owned();
    std::fs::write(root.join("documents").join(&path), text)?;
    let batch = |s: &mut Studio| -> Result<u64> {
        let Update::Batch { nonce, .. } = s.apply(Op::PreviewBatch(vec![path.clone()]))? else {
            bail!("batch")
        };
        Ok(nonce)
    };
    let n = batch(&mut s)?;
    ensure!(s.apply(Op::Commit(n.wrapping_add(1))).is_err());
    let n = batch(&mut s)?;
    s.apply(Op::Commit(n))?;
    ensure!(s.apply(Op::Commit(n)).is_err());
    let list = |filter| Note::List {
        filter,
        query: String::new(),
        offset: 0,
    };
    let id = knowledge(&mut s, list(Filter::Review))?
        .cards
        .first()
        .context("missing review")?
        .id;
    let query = || Note::List {
        filter: Filter::Search,
        query: "天蓝标记".into(),
        offset: 0,
    };
    ensure!(knowledge(&mut s, query())?.cards.is_empty());
    knowledge(
        &mut s,
        Note::Change {
            id,
            action: Action::Publish,
        },
    )?;
    let found = knowledge(&mut s, query())?;
    ensure!(found.page_nonce != 0 && found.cards.first().map(|c| c.id) == Some(id));
    // Verify expired query_cache refreshes transparently on offset > 0 instead of failing.
    {
        let Update::Knowledge(p1) = s.apply(Op::Hybrid {
            facets: Box::new(dj_studio::records::Facets::default()),
            key: None,
            query: "天蓝标记".into(),
            offset: 0,
        })?
        else {
            bail!("missing hybrid page 1")
        };
        ensure!(p1.page_nonce != 0);
        if let Some(cache) = s.query_cache.as_mut() {
            cache.created -= std::time::Duration::from_secs(901);
        }
        let Update::Knowledge(p2) = s.apply(Op::Hybrid {
            facets: Box::new(dj_studio::records::Facets::default()),
            key: None,
            query: "天蓝标记".into(),
            offset: kb::PAGE_SIZE,
        })?
        else {
            bail!("missing hybrid page 2 after expiry")
        };
        ensure!(
            p2.notice.contains("已自动刷新"),
            "expected expired refresh notice, got {:?}",
            p2.notice
        );
    }
    // Verify paused-index indicator appears in search notice while native_settings.paused = 1.
    {
        s.kb.pause_index(true)?;
        let paused_found = knowledge(&mut s, query())?;
        ensure!(
            paused_found.notice.contains("索引已暂停"),
            "expected paused notice, got {:?}",
            paused_found.notice
        );
        s.kb.pause_index(false)?;
    }
    let hit = found.hits.first().context("missing published evidence")?;
    ensure!(hit.id == id && hit.lo < hit.hi);
    let original = knowledge(
        &mut s,
        Note::Citation {
            id,
            version: hit.version,
        },
    )?
    .selected
    .context("missing published revision")?;
    ensure!(original.body.get(hit.lo..hit.hi) == Some(hit.excerpt.as_str()));
    let a = knowledge(
        &mut s,
        Note::Ask {
            conversation: None,
            question: "天蓝标记".into(),
        },
    )?;
    let conversation = a.chat.context("missing answer")?;
    ensure!(!conversation.turns[0].citations.is_empty());
    knowledge(
        &mut s,
        Note::Change {
            id,
            action: Action::Pause,
        },
    )?;
    ensure!(knowledge(&mut s, query())?.cards.is_empty());
    let Update::Knowledge(renamed) = s.apply(Op::RenameChat(conversation.id, "归档核对".into()))?
    else {
        bail!("missing renamed chat")
    };
    ensure!(
        renamed
            .chat
            .context("missing local history")?
            .turns
            .first()
            .is_some_and(|turn| turn.retired),
        "重命名不能跳过已暂停的本地历史"
    );
    ensure!(knowledge(
        &mut s,
        Note::Citation {
            id,
            version: hit.version
        }
    )
    .is_err());
    let json = temp.path().join("chat.jsonl");
    std::fs::write(&json, r#"{"role":"user","content":"test note"}"#)?;
    ensure!(matches!(
        s.apply(Op::PreviewSource(json.to_string_lossy().to_string()))?,
        Update::Batch { .. }
    ));
    s.apply(Op::Abort)?;
    {
        use dj_studio::capture::Op as C;
        let cap = |s: &mut Studio, op| -> Result<dj_studio::capture::View> {
            let Update::Capture(v) = s.apply(Op::Capture(Box::new(op)))? else {
                bail!("capture")
            };
            Ok(*v)
        };
        let file = temp.path().join("右键验收.md");
        std::fs::write(&file, "# 验收\n一份隔离测试文件")?;
        crate::shell::queue(&root, vec![file.to_string_lossy().into_owned()])?;
        let view = cap(&mut s, C::Queue)?;
        ensure!(
            view.files.len() == 1 && !view.files[0].blocked,
            "右键队列未载入"
        );
        let token = view.token;
        let done = cap(
            &mut s,
            C::Process {
                token,
                index: 0,
                archive: Some(true),
                vision: None,
            },
        )?;
        ensure!(
            done.reviews == view.reviews + 1 && done.jobs[0].undo,
            "右键收录失败 {:?}",
            done.jobs
        );
        ensure!(
            cap(
                &mut s,
                C::Process {
                    token,
                    index: 0,
                    archive: Some(true),
                    vision: None
                }
            )
            .is_err(),
            "已使用的导入请求不应再次提交"
        );
        ensure!(
            std::fs::read_dir(root.join("assets"))?.next().is_some(),
            "未写入归档副本"
        );
        let after = cap(&mut s, C::Undo(done.jobs[0].id))?;
        ensure!(
            after.reviews == view.reviews
                && !after.jobs[0].undo
                && after.files[0].status == "已撤销"
        );
        let view = cap(&mut s, C::Scan(vec![file.to_string_lossy().into_owned()]))?;
        std::fs::write(&file, "# 发生了未授权变化")?;
        let bad = cap(
            &mut s,
            C::Process {
                token: view.token,
                index: 0,
                archive: None,
                vision: None,
            },
        )?;
        ensure!(
            bad.reviews == view.reviews && bad.jobs[0].entry.is_none(),
            "预览之后文件变化仍被导入"
        );
        for op in [
            Op::Records(Box::new(dj_studio::records::Op::Refresh)),
            Op::Agents(Box::new(dj_studio::agents::Op::Refresh)),
            Op::Sources(Box::new(dj_studio::sources::Op::Refresh)),
        ] {
            s.apply(op)?;
        }
    }
    Ok(())
}
