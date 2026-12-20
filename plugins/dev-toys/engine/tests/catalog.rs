use dj_devtools_engine::{actions, example, run};
use std::collections::HashSet;

#[test]
fn base64_examples_demonstrate_the_same_text_in_both_directions() {
    let decoded = run("base64-decode", example("base64-decode").0, "", None).unwrap();
    assert_eq!(decoded, example("base64-encode").0);
}

#[test]
fn every_menu_entry_has_a_runnable_example() {
    for (_, id, _, _, _) in actions() {
        let (input, option) = example(id);
        let result = run(id, input, option, None).unwrap_or_else(|error| panic!("{id} {error}"));
        assert!(!result.is_empty(), "{id}");
    }
}

#[test]
fn catalog_has_unique_stable_ids_and_eight_groups() {
    let menu = actions();
    assert_eq!(menu.first().map(|a| a.1), Some("format-json"));
    assert!(menu.len() <= 100);
    let mut ids = HashSet::new();
    let mut groups = HashSet::new();
    for (group, id, label, prompt, extra) in menu {
        assert!(ids.insert(id), "duplicate {id}");
        assert!((1..=32).contains(&id.len()));
        assert!(id
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-'));
        assert!(!group.is_empty() && !label.is_empty() && !prompt.is_empty());
        groups.insert(group);
        let (input, option) = example(id);
        assert!(!input.is_empty() || id == "time-now", "{id} needs a sample");
        assert!(option.is_empty() || !extra.is_empty(), "{id} hides options");
    }
    assert_eq!(groups.len(), 8);
    assert_eq!(example("unknown"), ("", ""));
}

#[test]
fn input_budget_is_shared_and_reported_in_bytes() {
    let input = "a".repeat(256 * 1024);
    let error = run("checksum", &input, "x", None).unwrap_err();
    assert!(error.contains("256 KiB"), "{error}");
    let bytes = vec![0; 256 * 1024 + 1];
    assert!(run("md5", "", "", Some(&bytes))
        .unwrap_err()
        .contains("256 KiB"));
}

#[test]
fn unknown_actions_and_inappropriate_files_are_not_silently_ignored() {
    assert!(run("not-an-action", "", "", None)
        .unwrap_err()
        .contains("未知"));
    assert!(run("format-json", "{}", "", Some(b"{}"))
        .unwrap_err()
        .contains("文件"));
}
