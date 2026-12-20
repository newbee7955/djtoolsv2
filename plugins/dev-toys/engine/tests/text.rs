use dj_devtools_engine::{actions, example, run};

fn compare(action: &str, input: &str, option: &str) -> String {
    run(action, input, option, None).unwrap_or_else(|err| panic!("{action} {option} {err}"))
}

#[test]
fn all_seven_templates_match_their_examples_and_can_be_overridden() {
    let templates = actions()
        .into_iter()
        .filter(|a| a.1.starts_with("regex-"))
        .collect::<Vec<_>>();
    assert_eq!(templates.len(), 7);
    for (_, id, _, _, _) in templates {
        let (text, _) = example(id);
        let output = compare(id, text, "");
        assert!(output.contains('【'), "{id} {output}");
        assert!(compare(id, "abc", "/b/").contains("a【b】c"));
    }
}

#[test]
fn regex_global_case_multiline_dotall_and_no_flags() {
    assert!(compare("regex", "aA", "a").contains("【a】【A】"));
    assert!(compare("regex", "AaA", "/A/").contains("【A】aA"));
    assert!(compare("regex", "AaA", "/a/g").contains("A【a】A"));
    assert!(compare("regex", "Aa\nA", "/^a/gim").contains("【A】a\n【A】"));
    assert!(compare("regex", "a\nb", "/a.b/s").contains("【a\nb】"));
    assert!(compare("regex", "a\nb", "/a.b/g").contains("0 处匹配"));
    assert!(compare("regex", "a/b", r"/a\/b/g").contains("【a/b】"));
}

#[test]
fn capture_details_include_named_groups_and_original_utf16_offsets() {
    let output = compare(
        "regex",
        "🙂豆角 abc-12 DEF-34",
        r"/(?<word>[a-z]+)-(\d+)/gi",
    );
    for part in [
        "2 处匹配",
        "🙂豆角 【abc-12】 【DEF-34】",
        "#1  位置 5",
        "word",
        "分组 2",
        "34",
    ] {
        assert!(output.contains(part), "{part} missing in {output}");
    }
}

#[test]
fn common_lookaround_backreferences_and_zero_length_matches_progress() {
    assert!(compare("regex", "ab ab cd", r"/(\w+) \1/g").contains("【ab ab】 cd"));
    assert!(compare("regex", "abcabc", r"/(?<=a)b(?=c)/g").contains("a【b】ca【b】c"));
    assert!(compare("regex", "豆豆", "/(?=豆)/g").contains("【】豆【】豆"));
}

#[test]
fn invalid_patterns_and_resource_limits_are_explained() {
    for pattern in [
        "",
        "[",
        "/a/gg",
        "/a/z",
        "//g",
        &"a".repeat(5000),
        "((a{999999999}){999999999}){999999999}",
    ] {
        let err = run("regex", "test", pattern, None).unwrap_err();
        assert!(err.contains("正则"), "{pattern} {err}");
    }
    assert!(run("regex", &"a".repeat(8000), "/a/g", None)
        .unwrap_err()
        .contains("匹配"));
    assert!(run("regex", &"a".repeat(100000), "/(?=(.*))/g", None)
        .unwrap_err()
        .contains("768 KiB"));
}

#[test]
fn line_diff_preserves_context_counts_additions_and_deletions() {
    let output = compare("diff-lines", "aa\nbb\ncc\n", "aa\nxy\nzz\ncc\n");
    assert!(
        output.contains("新增 +2") && output.contains("删除 -1"),
        "{output}"
    );
    assert!(output.contains("  aa\n- bb\n+ xy\n+ zz\n  cc"), "{output}");
    assert!(compare("diff-lines", "", "new").contains("+ new"));
    assert!(compare("diff-lines", "same", "same").contains("一致"));
    assert!(compare("diff-lines", "old\n", "old").contains("无换行"));
}

#[test]
fn word_and_character_diff_have_distinct_granularity() {
    let words = compare("diff-words", "hello toolbox", "hello toolkit");
    let chars = compare("diff-chars", "hello toolbox", "hello toolkit");
    assert!(words.contains("hello [-toolbox-]{+toolkit+}"), "{words}");
    assert!(words.contains("新增 +1") && words.contains("删除 -1"));
    assert!(chars.contains("hello tool[-box-]{+kit+}"), "{chars}");
    assert!(chars.contains("新增 +3") && chars.contains("删除 -3"));
    let chinese = compare("diff-chars", "豆角🙂", "豆角🚀");
    assert!(chinese.contains("豆角[-🙂-]{+🚀+}"), "{chinese}");
    assert!(chinese.contains("新增 +1") && chinese.contains("删除 -1"));
}
