use super::*;
use std::fs;

#[test]
fn abrupt_exit_releases_preview_even_without_destructors() {
    // Run this same test in a dedicated process without dropping the editor.
    // The parent verifies the OS closed the handle and the draft disappeared.
    const CHILD: &str = "DJ_VISUAL_TEST_PREVIEW_CHILD";
    if let Some(path) = std::env::var_os(CHILD) {
        let path = std::path::Path::new(&path);
        let theme = Theme {
            base: Base::Blue,
            ..Theme::default()
        };
        let _guard = Preview::begin(path, &theme).unwrap();
        assert!(load(path).blue);
        std::process::exit(23);
    }
    let root = tempfile::tempdir().unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "tests::abrupt_exit_releases_preview_even_without_destructors",
        ])
        .env(CHILD, root.path())
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(23));
    assert!(!root.path().join("theme.preview").exists());
    assert_eq!(load(root.path()), Tokens::default());
}

#[test]
fn presets_and_generated_colors_pass_contrast_checks() {
    assert_eq!(contrast(0, 0xffffff), 21.);
    for base in [Base::System, Base::Light, Base::Dark, Base::Blue] {
        for accent in [
            None,
            Some(Color(0)),
            Some(Color(0xffdd33)),
            Some(Color(0xffffff)),
        ] {
            let theme = Theme {
                base,
                colors: Colors {
                    accent,
                    ..Default::default()
                },
                ..Theme::default()
            };
            theme.validate().unwrap();
            for dark in [true, false] {
                let t = theme.resolve(dark);
                for (fg, bg) in [
                    (t.on_button, t.button),
                    (t.on_accent, t.accent),
                    (t.on_selected, t.selected),
                    (t.on_success_bg(), t.success_bg()),
                    (t.on_warning_bg(), t.warning_bg()),
                    (t.on_danger_bg(), t.danger_bg()),
                    (t.text, t.surface_subtle()),
                    (t.muted, t.surface_subtle()),
                ] {
                    assert!(contrast(fg, bg) >= 4.5);
                }
                for ink in [t.accent, t.danger, t.warning, t.success, t.muted] {
                    for bg in [
                        t.panel,
                        t.background,
                        t.sidebar,
                        t.surface_subtle(),
                        t.hover,
                        t.pressed,
                    ] {
                        assert!(contrast(ink, bg) >= 4.5);
                    }
                }
                if base == Base::System {
                    assert_eq!(t.dark, dark);
                }
            }
        }
    }
}

#[test]
fn validated_import_does_not_replace_active_or_existing_exports() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let file = root.join("薄荷.json");
    let mut theme = Theme {
        base: Base::Blue,
        ..Theme::default()
    };
    theme.colors.accent = Some("#7BE3AC".to_owned().try_into().unwrap());
    export(&file, &theme).unwrap();
    assert!(export(&file, &Theme::default()).is_err());
    assert_eq!(import(&file).unwrap(), theme);
    let mut doc = serde_json::to_value(theme).unwrap();
    for (field, value) in [
        ("font_size", 19),
        ("radius", -1),
        ("version", 2),
        ("unexpected", 5),
    ] {
        let mut bad = doc.clone();
        bad[field] = value.into();
        fs::write(&file, bad.to_string()).unwrap();
        assert!(import(&file).is_err());
    }
    for color in ["#junk", "#111111", "#GGGGGG", "#12345678"] {
        doc["colors"]["text"] = color.into();
        fs::write(&file, doc.to_string()).unwrap();
        assert!(import(&file).is_err());
    }
    fs::write(&file, vec![b' '; 17 * 1024]).unwrap();
    assert!(import(&file).is_err());
    assert_eq!(load(root), Tokens::default());
}

#[test]
fn live_preview_is_seen_by_new_windows_and_dies_with_owner() {
    let profile = tempfile::tempdir().unwrap();
    let root = profile.path();
    let mut watcher = Watcher::default();
    let mut theme = Theme {
        base: Base::Dark,
        ..Theme::default()
    };
    set_legacy(root, Base::Dark).unwrap();
    assert_eq!(watcher.poll(root), Some(theme.tokens()));
    assert_eq!(watcher.poll(root), None);
    theme.base = Base::Light;
    let mut guard = Preview::begin(root, &theme).unwrap();
    assert_eq!(watcher.poll(root), Some(theme.tokens()));
    assert_eq!(load(root), theme.tokens());
    theme.font_size = 18;
    guard.update(&theme).unwrap();
    assert_eq!(watcher.poll(root), Some(theme.tokens()));
    assert_eq!(watcher.poll(root), None);
    let other = tempfile::tempdir().unwrap();
    assert_eq!(load(other.path()), Tokens::default());
    drop(guard);
    assert!(watcher.poll(root).unwrap().dark);
    assert!(load(root).dark);
    assert!(!root.join("theme.preview").exists());
}

#[test]
fn save_is_atomic_and_cancel_keeps_last_saved_library() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut library = Library::default();
    library.active.base = Base::Blue;
    library.saved.push(("蓝调".into(), library.active));
    let mut watch = Watcher::default();
    let preview = Preview::begin(root, &library.active).unwrap();
    assert!(watch.poll(root).unwrap().blue);
    save(root, &library).unwrap();
    drop(preview);
    assert_eq!(watch.poll(root), None);
    set_legacy(root, Base::Dark).unwrap();
    assert_eq!(Library::read(root).unwrap(), library);
    let mut bad = library.clone();
    bad.saved.push(bad.saved[0].clone());
    assert!(save(root, &bad).is_err());
    assert_eq!(Library::read(root).unwrap(), library);
    fs::write(root.join("theme.json"), b"future").unwrap();
    assert_eq!(watch.poll(root), Some(Tokens::default()));
    save(root, &library).unwrap();
    assert_eq!(
        fs::read(root.join("theme-recovery.json")).unwrap(),
        b"future"
    );
    assert_eq!(watch.poll(root), Some(library.active.tokens()));
}
