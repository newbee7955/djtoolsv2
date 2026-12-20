use super::*;
#[test]
fn denies_expired_forged_wrong_kind_and_replayed_receipts() {
    let now = std::time::Instant::now();
    let mut output = Some(Output {
        receipt: 19,
        action: "format-json".into(),
        value: "data".into(),
        at: now,
    });
    assert!(consume(&mut output, 18, true, false).is_err());
    assert!(consume(&mut output, 19, false, false).is_err());
    assert!(consume(&mut output, 19, true, true).is_err());
    assert_eq!(consume(&mut output, 19, true, false).unwrap(), "data");
    assert!(consume(&mut output, 19, true, false).is_err());
    output = Some(Output {
        receipt: 22,
        action: "qr-code".into(),
        value: String::new(),
        at: now - std::time::Duration::from_secs(601),
    });
    assert!(consume(&mut output, 22, true, true).is_err());
}
#[test]
fn paths_reject_devices_unc_and_aliases() {
    for path in [
        "foo",
        "..\\file",
        "C:\\file.txt:ads",
        "\\\\?\\C:\\a",
        "\\\\server\\file",
        "C:\\..\\test",
        "C:\\foo\\con.txt",
        "C:\\file.",
    ] {
        assert!(local_file(path).is_err(), "{path}");
    }
    assert!(local_file("C:\\Test\\中文.txt").is_ok());
}

#[test]
fn old_profiles_are_never_a_file_capability() {
    // String-only checks. Never create files in another version's profile.
    for var in ["APPDATA", "LOCALAPPDATA"] {
        let base = std::env::var(var).unwrap();
        for folder in ["doujiao", "DOUJIAO-dev", "djtools", "豆角工具箱"] {
            let path = format!(r"{base}\{folder}\notes.txt");
            assert!(local_file(&path).is_err());
            assert!(crate::studio::safe_source(Path::new(&path)).is_err());
        }
    }
    assert!(local_file(r"C:\example\DOUJIA~1\settings.json").is_err());
}
#[test]
fn refuses_bad_png_and_does_not_follow_directory_links() {
    assert!(checked_png("data:image/png;base64,iVBORw0KGgo=").is_err());
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("folder");
    fs::create_dir(&folder).unwrap();
    let source = folder.join("file");
    fs::write(&source, b"abc").unwrap();
    assert!(pinned_local(&source, true).is_ok());
    let link = temp.path().join("alias");
    if std::os::windows::fs::symlink_dir(&folder, &link).is_ok() {
        assert!(pinned_local(&link.join("file"), true).is_err());
        assert!(pinned_local(&link.join("new.png"), false).is_err());
    }
}
