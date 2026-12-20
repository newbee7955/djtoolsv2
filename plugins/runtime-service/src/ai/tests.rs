use super::*;
#[test]
fn retained_key_does_not_move_to_another_endpoint() {
    assert!(resolve_key(
        Some(("https://first.test/v1", "test-key")),
        "https://second.test/v1",
        None
    )
    .is_err());
    assert_eq!(
        resolve_key(
            Some(("https://first.test/v1", "test-key")),
            "https://first.test/v1",
            None
        )
        .unwrap(),
        "test-key"
    );
    assert_eq!(
        resolve_key(
            Some(("https://first.test/v1", "test-key")),
            "https://first.test/v1",
            Some("")
        )
        .unwrap(),
        ""
    );
    assert_eq!(
        resolve_key(
            Some(("https://first.test/v1", "test-key")),
            "https://second.test/v1",
            Some("new")
        )
        .unwrap(),
        "new"
    );
    assert!(resolve_key(None, "https://first.test/v1", Some("a\r\nb")).is_err());
}

#[test]
fn query_prefix_does_not_modify_unsupported_models() {
    assert_eq!(
        query_text("bge-base-zh-v1.5", "问题"),
        "为这个句子生成表示以用于检索相关文章：问题"
    );
    assert!(query_text("qwen3-embedding:0.6b", "test").ends_with("Query:test"));
    assert_eq!(query_text("bge-m3", "question"), "question");
}

fn draft(url: &str) -> Draft {
    Draft {
        provider: Provider {
            name: "示例".into(),
            base_url: url.into(),
            model: "sample".into(),
            vision: true,
            max_tokens: Some(64),
            ..Provider::default()
        },
        key: Some("fake-test-key".into()),
    }
}
#[test]
fn config_is_private_persistent_and_validated_before_import() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut svc = Service::open(root.path())?;
    let a = svc.handle(Op::Save(draft("https://example.invalid/v1")))?;
    let mut p = a.chat("ask").unwrap().clone();
    assert!(p.has_key && !p.local);
    assert!(!serde_json::to_string(&a)?.contains("fake-test-key"));
    for file in std::fs::read_dir(root.path())? {
        let path = file?.path();
        if path.is_file() {
            assert!(!String::from_utf8_lossy(&std::fs::read(path)?).contains("fake-test-key"));
        }
    }
    let mut svc = Service::open(root.path())?;
    p.name = "重命名".into();
    let b = svc.handle(Op::Save(Draft {
        provider: p.clone(),
        key: None,
    }))?;
    assert!(b.providers[0].has_key);
    assert_eq!(b.providers[0].name, "重命名");
    let old = svc.export()?;
    let mut bad = old.clone();
    bad["roles"]["ollama_url"] = json!("https://example.invalid");
    assert!(svc.import(bad).is_err());
    assert_eq!(svc.export()?, old);
    let c = svc.handle(Op::Save(Draft {
        provider: p.clone(),
        key: Some("".into()),
    }))?;
    assert!(!c.providers[0].has_key);
    svc.import(old)?;
    assert!(svc.view().providers[0].has_key);
    assert!(svc
        .handle(Op::Enable(p.id.clone(), false))?
        .chat("ask")
        .is_none());
    assert!(svc
        .handle(Op::Enable(p.id.clone(), true))?
        .chat("ask")
        .is_some());
    assert!(svc.handle(Op::Delete(p.id))?.providers.is_empty());
    Ok(())
}

#[test]
fn invalid_urls_limits_and_roles_never_persist() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut svc = Service::open(root.path())?;
    for url in [
        "http://example.invalid",
        "https://key@example.invalid",
        "https://example.invalid?a=b",
        "https://example.invalid#foo",
    ] {
        assert!(svc.handle(Op::Save(draft(url))).is_err());
    }
    let mut d = draft("http://localhost:1234/v1");
    d.provider.timeout_secs = 0;
    assert!(svc.handle(Op::Save(d)).is_err());
    assert!(svc
        .handle(Op::Assign(Roles {
            chat: "unknown".into(),
            ..Roles::default()
        }))
        .is_err());
    assert!(svc
        .handle(Op::ProbeOllama("https://example.invalid".into()))
        .is_err());
    assert!(Service::open(root.path())?.view().providers.is_empty());
    Ok(())
}

// Local-only wire fixture. Never resolve or contact a real provider in tests.
fn fixture(
    responses: Vec<(&'static str, u16, Value)>,
) -> (String, std::thread::JoinHandle<Vec<Value>>) {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let handle = std::thread::spawn(move || {
        let mut bodies = Vec::new();
        for (path, code, output) in responses {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut input = BufReader::new(&stream);
            let mut line = String::new();
            input.read_line(&mut line).unwrap();
            assert_eq!(line.split_whitespace().nth(1), Some(path));
            let mut len = 0;
            loop {
                line.clear();
                assert!(input.read_line(&mut line).unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
                if let Some(x) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = x.trim().parse().unwrap()
                }
            }
            let mut data = vec![0; len];
            input.read_exact(&mut data).unwrap();
            bodies.push(if len > 0 {
                serde_json::from_slice(&data).unwrap()
            } else {
                Value::Null
            });
            let reply = output.to_string();
            write!(stream,"HTTP/1.1 {code} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",reply.len()).unwrap();
        }
        bodies
    });
    (url, handle)
}
#[test]
fn model_list_chat_vision_and_errors_are_sanitized() -> Result<()> {
    let success = json!({"choices":[{"message":{"content":"红色"}}],"usage":{"prompt_tokens":3,"completion_tokens":2}});
    let (url, thread) = fixture(vec![
        (
            "/v1/models",
            200,
            json!({"data":[{"id":"a","modalities":{"input":["image"]}},{"id":"fake-test-key"},{"id":"other","api":{"messages":true}}]}),
        ),
        ("/v1/chat/completions", 200, success.clone()),
        ("/v1/chat/completions", 200, success),
        (
            "/v1/chat/completions",
            401,
            json!({"error":"fake-test-key sensitive-content"}),
        ),
    ]);
    let root = tempfile::tempdir()?;
    let mut svc = Service::open(root.path())?;
    svc.set_proxy(Some("http://127.0.0.1:1".into()));
    let d = draft(&format!("{url}/v1"));
    let a = svc.handle(Op::Discover(d.clone()))?;
    assert_eq!(a.models.len(), 1);
    assert!(a.models[0].vision);
    let id = svc.handle(Op::Save(d))?.providers[0].id.clone();
    assert_eq!(svc.chat("ask", "private-question")?, "红色");
    assert!(!svc.handle(Op::TestVision(id.clone()))?.failed);
    let failure = svc.handle(Op::TestChat(id))?;
    assert!(failure.failed);
    assert_eq!(failure.usage[0].error, "HTTP 401");
    let public = serde_json::to_string(&failure)?;
    for secret in ["fake-test-key", "sensitive-content", "private-question"] {
        assert!(!public.contains(secret));
    }
    let bodies = thread.join().unwrap();
    assert_eq!(bodies[1]["max_tokens"], 64);
    assert_eq!(bodies[2]["messages"][0]["content"][1]["type"], "image_url");
    let mut svc = Service::open(root.path())?;
    assert_eq!(svc.view().usage.len(), 3);
    assert_eq!(svc.view().usage[1].total, 5);
    svc.handle(Op::ClearUsage)?;
    assert!(Service::open(root.path())?.view().usage.is_empty());
    Ok(())
}
#[test]
fn ollama_probes_gpu_and_remote_embeddings_preserve_order() -> Result<()> {
    let (url, thread) = fixture(vec![
        (
            "/api/tags",
            200,
            json!({"models":[{"name":"bge-m3:latest"}]}),
        ),
        (
            "/api/ps",
            200,
            json!({"models":[{"name":"bge-m3","size":100,"size_vram":95}]}),
        ),
        (
            "/api/embed",
            200,
            json!({"embeddings":[[1.0,2.0]],"prompt_eval_count":3}),
        ),
        (
            "/v1/embeddings",
            200,
            json!({"data":[{"index":1,"embedding":[2.0]},{"index":0,"embedding":[1.0]}]}),
        ),
        (
            "/v1/embeddings",
            200,
            json!({"data":[{"index":0,"embedding":[2.0]},{"index":0,"embedding":[1.0]}]}),
        ),
    ]);
    let root = tempfile::tempdir()?;
    let mut svc = Service::open(root.path())?;
    let probe = svc.handle(Op::ProbeOllama(format!("{url}/v1")))?;
    assert!(probe.ollama[0].detail.contains("GPU"));
    let mut roles = Roles {
        mode: EmbeddingMode::Ollama,
        ollama_url: url.clone(),
        ollama_model: "bge-m3".into(),
        ..Roles::default()
    };
    svc.handle(Op::Assign(roles.clone()))?;
    assert_eq!(svc.embed_query("test")?, vec![1., 2.]);
    let view = svc.handle(Op::Save(draft(&format!("{url}/v1"))))?;
    roles.mode = EmbeddingMode::Remote;
    roles.remote = view.providers[0].id.clone();
    svc.handle(Op::Assign(roles))?;
    let input = vec!["a".into(), "b".into()];
    assert_eq!(svc.embed(&input)?, vec![vec![1.], vec![2.]]);
    assert!(svc.embed(&input).is_err());
    thread.join().unwrap();
    Ok(())
}

#[test]
fn first_enabled_model_becomes_default_and_secret_rotation_invalidates_vectors() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut svc = Service::open(root.path())?;
    let mut d = draft("http://127.0.0.1:11434/v1");
    d.provider.enabled = false;
    let a = svc.handle(Op::Save(d))?;
    assert!(a.chat("ask").is_none());
    let id = a.providers[0].id.clone();
    let b = svc.handle(Op::Enable(id.clone(), true))?;
    assert_eq!(b.roles.chat, id);
    let roles = Roles {
        mode: EmbeddingMode::Remote,
        remote: id,
        ..b.roles
    };
    let active = svc.handle(Op::Assign(roles))?;
    let key = active.embedding_id();
    let mut p = active.providers[0].clone();
    p.name = "编辑名称".into();
    let renamed = svc.handle(Op::Save(Draft {
        provider: p.clone(),
        key: None,
    }))?;
    assert_eq!(renamed.embedding_id(), key);
    let rotated = svc.handle(Op::Save(Draft {
        provider: p,
        key: Some("synthetic-replacement".into()),
    }))?;
    assert_ne!(rotated.embedding_id(), key);
    assert!(!serde_json::to_string(&rotated)?.contains("synthetic-replacement"));
    Ok(())
}

#[test]
fn provider_timeout_bounds_are_enforced() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut svc = Service::open(root.path())?;
    for seconds in [4, 5, 60, 300, 301] {
        let mut d = draft("http://localhost:11434/v1");
        d.provider.timeout_secs = seconds;
        assert_eq!(
            svc.handle(Op::Save(d)).is_ok(),
            (5..=300).contains(&seconds)
        );
    }
    Ok(())
}

#[cfg(feature = "knowledge")]
#[test]
fn global_service_uses_assigned_model_and_only_approved_evidence() -> Result<()> {
    use dj_knowledge::{Action, Draft as Document, Knowledge, Op as Note};
    let vector = json!({"data":[{"index":0,"embedding":[0.5,0.2]}]});
    let (url, requests) = fixture(vec![
        ("/v1/embeddings", 200, vector.clone()),
        ("/v1/embeddings", 200, vector),
        (
            "/v1/chat/completions",
            200,
            json!({"choices":[{"message":{"content":"周五验收 [1]"}}]}),
        ),
    ]);
    let root = tempfile::tempdir()?;
    let mut kb = Knowledge::open(root.path())?;
    let mut svc = Service::open(root.path())?;
    let base = format!("{url}/v1");
    svc.handle(Op::Save(draft(&base)))?;
    let mut selected = draft(&base);
    selected.provider.model = "ask-only".into();
    selected.provider.name = "测试问答".into();
    let view = svc.handle(Op::Save(selected))?;
    let mut roles = view.roles;
    let id = view
        .providers
        .iter()
        .find(|p| p.model == "ask-only")
        .unwrap()
        .id
        .clone();
    roles.scenes.insert("ask".into(), id.clone());
    roles.mode = EmbeddingMode::Remote;
    roles.remote = id;
    let key = svc.handle(Op::Assign(roles))?.embedding_id();
    drop(svc);
    let mut svc = Service::open(root.path())?;
    for (title, body, private) in [
        ("知识示例", "天蓝标记对应周五验收", false),
        ("私密样本", "天蓝标记的私密计划", true),
        ("待审样本", "天蓝标记的未审核计划", false),
    ] {
        let id = kb
            .handle(Note::Capture(Document {
                title: title.into(),
                body: body.into(),
                private,
                ..Document::default()
            }))?
            .selected
            .unwrap()
            .id;
        if title == "知识示例" {
            kb.handle(Note::Change {
                id,
                action: Action::Publish,
            })?;
        }
    }
    assert_eq!(kb.rebuild_vectors(&key, |input| svc.embed(input))?, 1);
    let q = "天蓝标记";
    let query = svc.embed_query(q)?;
    let response =
        kb.answer_with_vectors(None, q, &key, &query, |prompt| svc.chat("ask", prompt))?;
    let chat = response.chat.unwrap();
    assert_eq!(chat.turns[0].answer, "周五验收 [1]");
    assert_eq!(chat.turns[0].citations.len(), 1);
    let bodies = requests.join().unwrap();
    assert_eq!(bodies[2]["model"], "ask-only");
    assert!(bodies[2].to_string().contains("周五验收"));
    for item in bodies {
        let text = item.to_string();
        assert!(!["私密", "待审", "未审核", "fake-test-key"]
            .iter()
            .any(|p| text.contains(p)));
    }
    assert_eq!(svc.view().usage.len(), 3);
    Ok(())
}

#[test]
fn merge_mode_preserves_existing_providers_and_delete_local_model() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut svc = Service::open(root.path())?;
    let mut backup_src = Service::open(tempfile::tempdir()?.path())?;
    let first = svc.handle(Op::Save(draft("https://first.invalid/v1")))?;
    let keep_id = first.providers[0].id.clone();

    let mut second_draft = draft("https://second.invalid/v1");
    second_draft.provider.name = "导入模型".into();
    let second = backup_src.handle(Op::Save(second_draft))?;
    let imported_id = second.providers[0].id.clone();
    let backup = backup_src.export()?;

    svc.import_with_mode(backup, dj_studio::RestoreMode::Merge)?;
    let merged = svc.view();
    assert!(merged.provider(&keep_id).is_some());
    assert!(merged.provider(&imported_id).is_some());
    assert_eq!(merged.roles.chat, keep_id);
    assert!(merged.system_total_memory_bytes > 0);
    assert!(svc.handle(Op::DeleteLocalModel("unknown".into())).is_err());
    Ok(())
}
