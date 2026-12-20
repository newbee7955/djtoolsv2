use dj_workspace::*;
use tempfile::tempdir;

#[test]
fn opens_local_workspace_and_preserves_source() -> anyhow::Result<()> {
    let profile = tempdir()?;
    let mut ws = Workspace::open(profile.path())?;
    let home = ws.handle(Op::Home)?;
    assert!(!home.read_only);
    assert!(home.entries.is_empty());
    let path = "测试.md".to_string();
    let text = "\u{feff}# Hello\r\n世界\r\n".to_string();
    let doc = ws
        .handle(Op::Create {
            path: path.clone(),
            text: text.clone(),
        })?
        .doc
        .unwrap();
    assert_eq!(doc.text, text);
    assert_eq!(ws.read(&path)?.version, doc.version);
    assert_eq!(ws.handle(Op::Open { path })?.doc.unwrap().text, text);
    Ok(())
}

use std::fs;
use std::io::Write;
use std::path::Path;

#[test]
fn draft_survives_external_move_of_parent() -> anyhow::Result<()> {
    let profile = tempdir()?;
    let ext = tempdir()?;
    let mut ws = Workspace::open(profile.path())?;
    ws.mount_writable(ext.path())?;
    ws.handle(Op::Mkdir { path: "sub".into() })?;
    let d = create(&mut ws, "sub/readme.md", "first")?;
    fs::rename(ext.path().join("sub"), ext.path().join("moved"))?;
    ws.handle(Op::Draft {
        path: d.path.clone(),
        version: d.version,
        text: "second".into(),
    })?;
    assert!(ws
        .handle(Op::List { dir: String::new() })?
        .drafts
        .contains(&d.path));
    ws.handle(Op::DiscardDraft { path: d.path })?;
    Ok(())
}

fn create(ws: &mut Workspace, path: &str, text: &str) -> anyhow::Result<Document> {
    Ok(ws
        .handle(Op::Create {
            path: path.into(),
            text: text.into(),
        })?
        .doc
        .unwrap())
}
fn save(ws: &mut Workspace, doc: &Document, text: &str) -> anyhow::Result<Document> {
    Ok(ws
        .handle(Op::Save {
            path: doc.path.clone(),
            version: doc.version.clone(),
            text: text.into(),
        })?
        .doc
        .unwrap())
}
#[test]
fn drafts_survive_conflict_and_restart_then_can_be_discarded() -> anyhow::Result<()> {
    let profile = tempdir()?;
    let mut ws = Workspace::open(profile.path())?;
    let doc = create(&mut ws, "笔记.md", "initial")?;
    fs::write(profile.path().join("documents/笔记.md"), "external")?;
    assert!(save(&mut ws, &doc, "mine").is_err());
    drop(ws);
    let mut ws = Workspace::open(profile.path())?;
    let reopened = ws.read(&doc.path)?;
    assert_eq!(reopened.text, "external");
    let draft = reopened.draft.unwrap();
    assert_eq!(draft.version, doc.version);
    assert_eq!(draft.text, "mine");
    ws.handle(Op::DiscardDraft {
        path: doc.path.clone(),
    })?;
    assert!(ws.read(&doc.path)?.draft.is_none());
    Ok(())
}
#[test]
fn history_and_diff_protected_by_versions() -> anyhow::Result<()> {
    let profile = tempdir()?;
    let mut ws = Workspace::open(profile.path())?;
    let doc = create(&mut ws, "file.txt", "first\n")?;
    let newer = save(&mut ws, &doc, "second\n")?;
    let path = doc.path.clone();
    let id = ws.handle(Op::History { path: path.clone() })?.history[0]
        .id
        .clone();
    let diff = ws
        .handle(Op::Diff {
            path: path.clone(),
            id: id.clone(),
        })?
        .diff;
    assert!(diff.contains("-first") && diff.contains("+second"));
    assert!(ws
        .handle(Op::Revert {
            path: path.clone(),
            id: id.clone(),
            version: doc.version
        })
        .is_err());
    let restored = ws
        .handle(Op::Revert {
            path: path.clone(),
            id,
            version: newer.version,
        })?
        .doc
        .unwrap();
    assert_eq!(restored.text, doc.text);
    assert_eq!(ws.handle(Op::History { path })?.history.len(), 2);
    Ok(())
}
#[test]
fn move_copy_and_trash_keep_distinct_content_and_metadata() -> anyhow::Result<()> {
    let profile = tempdir()?;
    let mut ws = Workspace::open(profile.path())?;
    ws.handle(Op::Mkdir {
        path: "目录".into(),
    })?;
    let doc = create(&mut ws, "目录/文件.md", "old")?;
    let doc = save(&mut ws, &doc, "new")?;
    ws.handle(Op::Favorite {
        path: doc.path.clone(),
    })?;
    ws.handle(Op::Draft {
        path: doc.path.clone(),
        version: doc.version,
        text: "pending".into(),
    })?;
    ws.handle(Op::Copy {
        path: "目录".into(),
        to: "副本".into(),
    })?;
    let v = ws.handle(Op::Move {
        path: "目录".into(),
        to: "之后".into(),
    })?;
    let path = "之后/文件.md".to_string();
    assert!(v.favorites.contains(&path) && v.recent.contains(&path) && v.drafts.contains(&path));
    assert_eq!(
        ws.handle(Op::History { path: path.clone() })?.history.len(),
        1
    );
    assert_eq!(ws.read("副本/文件.md")?.text, "new");
    assert!(ws.read("副本/文件.md")?.draft.is_none());
    let trash = ws
        .handle(Op::Trash {
            path: "之后".into(),
        })?
        .trash;
    assert!(ws.read(&path).is_err());
    assert_eq!(trash.len(), 1);
    drop(ws);
    let mut ws = Workspace::open(profile.path())?;
    ws.handle(Op::Restore {
        id: trash[0].id.clone(),
    })?;
    assert_eq!(ws.read(&path)?.text, "new");
    assert_eq!(ws.read(&path)?.draft.unwrap().text, "pending");
    Ok(())
}
#[test]
fn traversal_devices_and_known_v1_paths_are_denied() -> anyhow::Result<()> {
    let profile = tempdir()?;
    let mut ws = Workspace::open(profile.path())?;
    for path in [
        "../x.txt",
        "/etc/a",
        "A:/b.md",
        "t.md:s",
        "nul.txt",
        "com1.md",
        "file.. ",
        ".git/HEAD",
        "a//b",
        "a\\b.md",
        "doujiao/a.md",
        "djtools/a.txt",
        "doujiao-profile/x.md",
        "foo~1.md",
        "bad.exe",
        "file.lnk",
    ] {
        assert!(create(&mut ws, path, "x").is_err(), "{path}");
    }
    let ext = tempdir()?;
    for name in [
        "doujiao",
        "doujiao-develop",
        "djtools",
        "Doujiao2",
        "Windows",
    ] {
        let dir = ext.path().join(name);
        fs::create_dir(&dir)?;
        assert!(ws.mount_writable(&dir).is_err());
        assert!(ws.save_as(&dir.join("a.md"), "x").is_err());
    }
    assert!(ws.mount(profile.path()).is_err());
    assert!(ws
        .mount_writable(&profile.path().join("documents"))
        .is_err());
    Ok(())
}
#[test]
fn mount_read_only_is_ephemeral_and_distinct_drafts_are_local() -> anyhow::Result<()> {
    let profile = tempdir()?;
    let ext = tempdir()?;
    fs::write(ext.path().join("note.md"), "there")?;
    let mut ws = Workspace::open(profile.path())?;
    let local = create(&mut ws, "note.md", "here")?;
    let root_id = ws.root_id().to_string();
    let v = ws.mount(ext.path())?;
    assert!(v.read_only);
    assert_ne!(v.root_id, root_id);
    let outside = ws.read(&local.path)?;
    assert!(outside.read_only);
    assert_eq!(outside.text, "there");
    assert!(save(&mut ws, &outside, "no").is_err());
    assert!(ws
        .handle(Op::Trash {
            path: local.path.clone()
        })
        .is_err());
    ws.handle(Op::Draft {
        path: local.path.clone(),
        version: outside.version.clone(),
        text: "save locally".into(),
    })?;
    assert_eq!(fs::read_dir(ext.path())?.count(), 1);
    drop(ws);
    let mut ws = Workspace::open(profile.path())?;
    assert_eq!(ws.root_id(), root_id);
    assert!(ws.read(&local.path)?.draft.is_none());
    ws.mount_writable(ext.path())?;
    assert_eq!(ws.read(&local.path)?.draft.unwrap().text, "save locally");
    save(&mut ws, &outside, "changed")?;
    assert_eq!(fs::read_to_string(ext.path().join("note.md"))?, "changed");
    assert_eq!(ws.handle(Op::Home)?.root_id, root_id);
    Ok(())
}
#[test]
fn search_import_export_and_kb_selection_have_explicit_limits() -> anyhow::Result<()> {
    let profile = tempdir()?;
    let ext = tempdir()?;
    let mut ws = Workspace::open(profile.path())?;
    ws.handle(Op::Mkdir { path: "子".into() })?;
    let source = ext.path().join("src.json");
    fs::write(&source, r#"{"text":"检索文档"}"#)?;
    let imported = ws.import(&source, "子")?;
    assert!(
        imported.doc.is_none(),
        "import must not implicitly open the editor"
    );
    assert_eq!(imported.dir, "子");
    assert!(ws.import(&source, "子").is_err());
    create(&mut ws, "text.csv", "x,检索")?;
    let image = ext.path().join("pic.png");
    fs::write(&image, [1, 0, 255])?;
    ws.import(&image, "")?;
    assert!(ws.read("pic.png").is_err());
    let hits = ws.handle(Op::Search {
        query: "检索".into(),
    })?;
    assert_eq!(hits.entries.len(), 2);
    assert!(hits.entries.iter().all(|e| e.snippet.contains("检索")));
    assert_eq!(ws.documents(&["".into(), "子/src.json".into()])?.len(), 2);
    assert!(ws.documents(&[]).is_err());
    let out = ext.path().join("out.json");
    ws.export("子/src.json", &out)?;
    assert_eq!(fs::read(&source)?, fs::read(&out)?);
    assert!(ws.save_as(&out, "other").is_err());
    ws.save_as(&ext.path().join("render.html"), "<p>中文</p>")?;
    assert!(create(&mut ws, "large.md", &"t".repeat(MAX_TEXT_BYTES + 1)).is_err());
    Ok(())
}
#[test]
fn no_overwrites_or_aliases() -> anyhow::Result<()> {
    let profile = tempdir()?;
    let ext = tempdir()?;
    let mut ws = Workspace::open(profile.path())?;
    let doc = create(&mut ws, "file.md", "mine")?;
    assert!(create(&mut ws, "file.md", "wrong").is_err());
    assert!(ws.handle(Op::Trash { path: "".into() }).is_err());
    let target = ext.path().join("copy.md");
    fs::hard_link(profile.path().join("documents/file.md"), &target)?;
    assert!(ws.read("file.md").is_err());
    assert!(save(&mut ws, &doc, "other").is_err());
    assert!(ws
        .handle(Op::Trash {
            path: doc.path.clone()
        })
        .is_err());
    assert!(ws
        .handle(Op::Move {
            path: doc.path.clone(),
            to: "two.md".into()
        })
        .is_err());
    assert_eq!(fs::read_to_string(&target)?, "mine");
    Ok(())
}
#[test]
fn cannot_read_or_write_through_links() -> anyhow::Result<()> {
    let profile = tempdir()?;
    let ext = tempdir()?;
    let mut ws = Workspace::open(profile.path())?;
    let alias = profile.path().join("documents").join("alias");
    #[cfg(unix)]
    std::os::unix::fs::symlink(ext.path(), &alias)?;
    #[cfg(windows)]
    {
        let exit = std::process::Command::new("cmd")
            .args(["/d", "/c", "mklink", "/j"])
            .arg(&alias)
            .arg(ext.path())
            .status()?;
        assert!(exit.success());
    }
    fs::write(ext.path().join("secret.md"), "secret")?;
    assert!(ws.read("alias/secret.md").is_err());
    assert!(create(&mut ws, "alias/x.md", "wrong").is_err());
    assert!(!ext.path().join("x.md").exists());
    assert!(ws.handle(Op::Home)?.entries.is_empty());
    assert!(ws
        .handle(Op::Search {
            query: "secret".into()
        })?
        .entries
        .is_empty());
    fs::remove_dir(&alias).or_else(|_| fs::remove_file(&alias))?;
    Ok(())
}

fn git_object(dir: &Path, kind: &str, data: &[u8]) -> anyhow::Result<String> {
    use sha1::{Digest, Sha1};
    let raw = [format!("{kind} {}\0", data.len()).as_bytes(), data].concat();
    let id = hex::encode(Sha1::digest(&raw));
    let path = dir.join("objects").join(&id[..2]).join(&id[2..]);
    fs::create_dir_all(path.parent().unwrap())?;
    let mut encoder =
        flate2::write::ZlibEncoder::new(fs::File::create(&path)?, flate2::Compression::default());
    encoder.write_all(&raw)?;
    encoder.finish()?;
    Ok(id)
}

#[test]
fn git_is_read_only_without_external_commands() -> anyhow::Result<()> {
    let profile = tempdir()?;
    let mut ws = Workspace::open(profile.path())?;
    let doc = create(&mut ws, "readme.md", "local edit\n")?;
    let repo = profile.path().join("documents/.git");
    fs::create_dir_all(repo.join("refs/heads"))?;
    let blob = git_object(&repo, "blob", b"committed\n")?;
    let tree = git_object(
        &repo,
        "tree",
        &[b"100644 readme.md\0".as_slice(), &hex::decode(&blob)?].concat(),
    )?;
    let commit = git_object(
        &repo,
        "commit",
        format!(
            "tree {tree}\nauthor A <a@b> 1 +0000\ncommitter A <a@b> 1 +0000\n\nInitial commit\n"
        )
        .as_bytes(),
    )?;
    fs::write(repo.join("HEAD"), "ref: refs/heads/main\n")?;
    fs::write(repo.join("refs/heads/main"), commit)?;
    let view = ws.handle(Op::Git {
        path: doc.path.clone(),
    })?;
    assert!(
        view.diff.contains("Initial commit")
            && view.diff.contains("+local edit")
            && view.diff.contains("-committed"),
        "{}",
        view.diff
    );
    fs::write(repo.join("HEAD"), "ref: ../../other\n")?;
    assert!(ws
        .handle(Op::Git {
            path: doc.path.clone()
        })
        .is_err());
    assert_eq!(ws.read(&doc.path)?.text, doc.text);
    Ok(())
}

#[test]
fn save_cannot_replace_a_file_still_open_for_writing() -> anyhow::Result<()> {
    let profile = tempdir()?;
    let mut ws = Workspace::open(profile.path())?;
    let doc = create(&mut ws, "readme.md", "initial")?;
    let path = profile.path().join("documents/readme.md");
    let writer = fs::OpenOptions::new().write(true).open(&path)?;
    #[cfg(windows)]
    assert!(save(&mut ws, &doc, "replacement").is_err());
    drop(writer);
    assert_eq!(fs::read_to_string(&path)?, "initial");
    assert_eq!(save(&mut ws, &doc, "replacement")?.text, "replacement");
    Ok(())
}

#[test]
fn ancestors_cannot_expose_or_remove_v1_profiles() -> anyhow::Result<()> {
    let profile = tempdir()?;
    let ext = tempdir()?;
    let mut ws = Workspace::open(profile.path())?;
    for name in [
        "doujiao",
        "doujiao-beta",
        "DJTOOLS",
        "豆角",
        "Doujiao2",
        "AppData/Roaming/doujiao",
    ] {
        let dir = ext.path().join("outer").join(name);
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("file.md"), "legacy-secret")?;
        assert!(ws.mount(&dir).is_err());
        assert!(ws.import(&dir.join("file.md"), "").is_err());
    }
    ws.mount_writable(ext.path())?;
    assert!(ws
        .handle(Op::Search {
            query: "legacy-secret".into()
        })?
        .entries
        .is_empty());
    assert!(ws
        .handle(Op::Trash {
            path: "outer".into()
        })
        .is_err());
    assert!(ws
        .handle(Op::Move {
            path: "outer".into(),
            to: "moved".into()
        })
        .is_err());
    assert!(ext.path().join("outer/doujiao/file.md").is_file());
    Ok(())
}

#[test]
fn windows_local_temp_can_be_a_dialog_target_without_opening_appdata() -> anyhow::Result<()> {
    let profile = tempdir()?;
    let tmp = tempdir()?;
    let mut ws = Workspace::open(profile.path())?;
    let chosen = tmp.path().join("AppData/Local/Temp/dj-smoke");
    fs::create_dir_all(&chosen)?;
    ws.mount(&chosen)?;
    assert!(ws.mount(&tmp.path().join("AppData")).is_err());
    Ok(())
}

#[test]
fn a_deleted_document_does_not_strand_its_draft() -> anyhow::Result<()> {
    let profile = tempdir()?;
    let mut ws = Workspace::open(profile.path())?;
    let doc = create(&mut ws, "draft.md", "initial")?;
    ws.handle(Op::Draft {
        path: doc.path.clone(),
        version: doc.version,
        text: "recovered".into(),
    })?;
    fs::remove_file(profile.path().join("documents/draft.md"))?;
    drop(ws);
    let mut ws = Workspace::open(profile.path())?;
    assert!(ws.read(&doc.path).is_err());
    let view = ws.handle(Op::Open { path: doc.path })?;
    let recovery = view.doc.unwrap();
    assert!(recovery.read_only);
    assert_eq!(recovery.text, "recovered");
    assert!(!profile.path().join("documents/draft.md").exists());
    assert!(!view.message.is_empty());
    Ok(())
}
#[test]
fn old_profile_is_never_initialized_as_workspace() -> anyhow::Result<()> {
    let tmp = tempdir()?;
    let old = tmp.path().join("AppData/Roaming/doujiao-dev");
    fs::create_dir_all(&old)?;
    assert!(Workspace::open(&old).is_err());
    assert_eq!(fs::read_dir(&old)?.count(), 0);
    Ok(())
}

#[test]
fn named_snapshot_is_bound_to_document_and_removable() -> anyhow::Result<()> {
    let profile = tempdir()?;
    let mut ws = Workspace::open(profile.path())?;
    let path = create(&mut ws, "文件.md", "old")?.path;
    create(&mut ws, "else.md", "untouched")?;
    let v = ws.handle(Op::Milestone {
        path: path.clone(),
        label: "里程碑".into(),
        text: "draft".into(),
    })?;
    let id = v.history[0].id.clone();
    assert_eq!(v.history[0].label, "里程碑");
    assert!(ws
        .handle(Op::DeleteSnapshot {
            path: "else.md".into(),
            id: id.clone()
        })
        .is_err());
    assert_eq!(
        ws.handle(Op::CopySnapshot {
            path: path.clone(),
            id: id.clone()
        })?
        .clipboard
        .as_deref(),
        Some("draft")
    );
    assert_eq!(ws.read(&path)?.text, "old");
    assert!(ws
        .handle(Op::DeleteSnapshot { path, id })?
        .history
        .is_empty());
    Ok(())
}

#[test]
fn scoped_git_commit_compare_restore() -> anyhow::Result<()> {
    let profile = tempdir()?;
    let mut ws = Workspace::open(profile.path())?;
    let doc = create(&mut ws, "笔记 1.md", "old")?;
    let other = create(&mut ws, "other.md", "different")?;
    let run = |ws: &mut Workspace, action| {
        ws.handle(Op::Repository {
            path: doc.path.clone(),
            action,
        })
    };
    if let Err(e) = run(&mut ws, GitAction::Init) {
        if e.to_string().contains("未找到 Git") {
            return Ok(());
        }
        return Err(e);
    }
    let repo = profile.path().join("documents/.git");
    let cfg = fs::read_to_string(repo.join("config"))?;
    fs::write(
        repo.join("config"),
        format!("{cfg}\n[core]\n hooksPath = hooks\n"),
    )?;
    assert!(run(&mut ws, GitAction::Status).is_err());
    fs::write(repo.join("config"), cfg)?;
    let v = run(
        &mut ws,
        GitAction::Commit {
            message: "第一版".into(),
            version: doc.version.clone(),
        },
    )?;
    assert_eq!(v.history.len(), 1);
    let id = v.history[0].id.clone();
    let current = save(&mut ws, &doc, "new")?;
    assert!(run(&mut ws, GitAction::Compare { id: id.clone() })?
        .diff
        .contains("+new"));
    assert!(run(
        &mut ws,
        GitAction::Restore {
            id: id.clone(),
            version: doc.version.clone()
        }
    )
    .is_err());
    run(
        &mut ws,
        GitAction::Restore {
            id,
            version: current.version,
        },
    )?;
    assert_eq!(ws.read(&doc.path)?.text, "old");
    assert_eq!(ws.read(&other.path)?.text, other.text);
    assert!(ws
        .handle(Op::Repository {
            path: other.path,
            action: GitAction::Status
        })?
        .history
        .is_empty());
    Ok(())
}

#[test]
fn external_open_probe_and_rename_preserve_the_origin() -> anyhow::Result<()> {
    let profile = tempdir()?;
    let external = tempdir()?;
    let mut ws = Workspace::open(profile.path())?;
    let file = external.path().join("笔记.md");
    fs::write(&file, "原文")?;
    let d = ws.open_external(&file, false, None)?.doc.unwrap();
    assert!(d.read_only);
    assert!(save(&mut ws, &d, "修改").is_err());
    assert!(ws.open_external(&file, true, Some("替换".into())).is_err());
    assert!(ws.read(&d.path)?.read_only);
    fs::write(&file, "外部变更")?;
    let check = ws.handle(Op::Probe {
        path: d.path.clone(),
        version: d.version,
    })?;
    assert_eq!(check.external.unwrap().text, "外部变更");
    let copy = external.path().join("副本.md");
    let d = ws
        .open_external(&copy, true, Some("副本".into()))?
        .doc
        .unwrap();
    let moved = ws
        .handle(Op::RenameDocument {
            path: d.path,
            version: d.version,
            to: "另名.md".into(),
        })?
        .doc
        .unwrap();
    assert_eq!(moved.text, "副本");
    assert_eq!(fs::read_to_string(file)?, "外部变更");
    assert!(!copy.exists());
    Ok(())
}

#[test]
fn recursive_listing_and_read_only_large_preview() -> anyhow::Result<()> {
    let profile = tempdir()?;
    let mut ws = Workspace::open(profile.path())?;
    ws.handle(Op::Mkdir {
        path: "nested".into(),
    })?;
    let path = "nested/large.md";
    let text = "字".repeat(MAX_TEXT_BYTES / 3 + 1);
    fs::write(profile.path().join("documents").join(path), &text)?;
    assert!(ws.read(path).is_err());
    assert_eq!(ws.read_large_text(path)?, Some(text));
    let (rows, partial) = ws.scan("")?;
    assert!(!partial);
    assert!(rows.iter().any(|f| f.path == path && !f.is_text));
    assert!(ws.scan("..").is_err());
    Ok(())
}
