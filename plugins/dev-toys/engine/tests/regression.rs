use dj_devtools_engine::{example, run};
#[test]
fn yaml_cannot_silently_lose_values() {
    assert!(run("json-to-yaml", r#"{"<<":{"name":"abc"},"a":1}"#, "", None).is_err());
    assert!(run("yaml-to-json", "'<<': {a: 1}", "", None).is_err());
    for text in [
        "1: one\n\"1\": two",
        "1.0e+30: one\n'1e+30': two",
        "list:\n  - {true: a, 'true': b}",
        "v: [.nan]",
        "v: .inf",
        "v: -.inf",
    ] {
        assert!(run("yaml-to-json", text, "", None).is_err(), "{text}");
    }
}
#[test]
fn chinese_ipv4_boundaries() {
    let (_, pat) = example("regex-ipv4");
    let out = run("regex-ipv4", "节点192.168.1.1可用", pat, None).unwrap();
    assert!(out.contains("【192.168.1.1】"), "{out}");
}
#[test]
fn cron_steps_reset_at_the_hour() {
    let out = run("cron", "*/45 * * * *", "", None).unwrap();
    assert!(out.contains("每小时"), "{out}");
}
