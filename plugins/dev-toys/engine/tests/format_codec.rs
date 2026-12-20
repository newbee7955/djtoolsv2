use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use dj_devtools_engine::run;

fn transform(action: &str, input: &str, extra: &str) -> String {
    run(action, input, extra, None).unwrap_or_else(|error| panic!("{action}: {error}"))
}

#[test]
fn malformed_nested_documents_do_not_exhaust_the_worker_stack() {
    std::thread::Builder::new()
        .stack_size(1024 * 1024)
        .spawn(|| {
            let deep = format!("{}0{}", r#"{"a":"#.repeat(200), "}".repeat(200));
            for action in ["yaml-to-json", "format-json", "json-to-yaml"] {
                assert!(run(action, &deep, "", None).is_err());
            }
            assert!(run("regex", "", &"(".repeat(500), None).is_err());
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn pretty_json_retains_field_order_and_whitespace_inside_values() {
    let input = r#"{"z":"  豆角  ","a":[1,true,null]}"#;
    for (mode, space) in [("", "  "), ("2", "  "), ("4", "    "), ("tab", "\t")] {
        let pretty = transform("format-json", input, mode);
        assert!(pretty.starts_with(&format!("{{\n{space}\"z\": \"  豆角  \",")));
        assert_eq!(transform("minify-json", &pretty, ""), input);
    }
    assert!(run("format-json", input, "9", None)
        .unwrap_err()
        .contains("缩进"));
}

#[test]
fn yaml_merges_respect_overrides_and_duplicate_keys_are_reported() {
    let yaml = "defaults: &default\n  enabled: true\n  id: 1\ncustom:\n  <<: *default\n  id: 2";
    let result: serde_json::Value =
        serde_json::from_str(&transform("yaml-to-json", yaml, "")).unwrap();
    assert_eq!(result["custom"]["enabled"], true);
    assert_eq!(result["custom"]["id"], 2);
    assert!(result["custom"].get("<<").is_none());
    assert!(run("yaml-to-json", "a: 1\na: 2", "", None).is_err());
}

#[test]
fn json_yaml_roundtrip_preserves_types() {
    let input = r#"{"name":"豆角","id":"007","test":"false","list":[1,2.5,false,null]}"#;
    let yaml = transform("json-to-yaml", input, "");
    assert!(yaml.contains("name: 豆角"));
    let pretty = transform("yaml-to-json", &yaml, "tab");
    assert!(pretty.contains("\n\t\"id\": \"007\""));
    assert_eq!(transform("minify-json", &pretty, ""), input);
}

#[test]
fn invalid_documents_report_locations_and_trailing_documents_are_rejected() {
    let error = run("format-json", "{\n \"abc\": }", "", None).unwrap_err();
    assert!(
        error.contains("JSON") && error.contains("2 行") && error.contains("列"),
        "{error}"
    );
    let error = run("yaml-to-json", "tags: [a, b\nunclosed", "", None).unwrap_err();
    assert!(error.contains("YAML") && error.contains("行"), "{error}");
    for (action, input) in [
        ("yaml-to-json", "a: 1\n---\nb: 2"),
        ("yaml-to-json", " "),
        ("minify-json", "true false"),
    ] {
        assert!(run(action, input, "", None).is_err());
    }
}

#[test]
fn formatting_aborts_large_expansion() {
    let json = format!("{}{}1{}", "[".repeat(60), "0,".repeat(4000), "]".repeat(60));
    assert!(run("format-json", &json, "4", None)
        .unwrap_err()
        .contains("768 KiB"));
    let yaml = format!("a: &a {}\nb: [{}]", "x".repeat(32000), "*a,".repeat(1000));
    assert!(run("yaml-to-json", &yaml, "", None).is_err());
    for action in ["format-json", "yaml-to-json"] {
        let deep = format!("{}0{}", "[".repeat(200), "]".repeat(200));
        assert!(run(action, &deep, "", None).is_err());
    }
}

#[test]
fn base64_utf8_text_and_raw_file_bytes() {
    let input = " \n中文🙂\t ";
    let encoded = transform("base64-encode", input, "");
    assert_eq!(transform("base64-decode", &encoded, ""), input);
    assert_eq!(transform("base64-decode", "\nYQ \r\n", ""), "a");
    assert_eq!(
        run("base64-encode", "ignored", "", Some(&[0, 255, 1])).unwrap(),
        "AP8B"
    );
    assert!(run("base64-decode", "AP8B", "", None)
        .unwrap_err()
        .contains("UTF-8"));
    for bad in ["?ZZ", "a", "A==", "YQ="] {
        assert!(run("base64-decode", bad, "", None).is_err());
    }
}

#[test]
fn url_component_matches_javascript_for_reserved_characters() {
    let input = "中 ?/&=+%!'()*-._~";
    let encoded = "%E4%B8%AD%20%3F%2F%26%3D%2B%25!'()*-._~";
    assert_eq!(transform("url-encode", input, ""), encoded);
    assert_eq!(transform("url-decode", encoded, ""), input);
    assert_eq!(transform("url-decode", "a+b", ""), "a+b");
    for bad in ["%", "%F", "%xy", "%FF", "%中"] {
        assert!(run("url-decode", bad, "", None).is_err());
    }
}

#[test]
fn html_decode_returns_text_nodes_without_interpreting_escaped_tags_twice() {
    let html = r#"<p title="1 > 0">A &amp; B</p><!-- hidden --><b>&lt;br&gt;</b>"#;
    assert_eq!(transform("html-decode", html, ""), "A & B<br>");
}

#[test]
fn html_entities_are_decoded_exactly_once() {
    let input = "<a title=\"&\">'豆角'</a>";
    let encoded = "&lt;a title=&quot;&amp;&quot;&gt;&#039;豆角&#039;&lt;/a&gt;";
    assert_eq!(transform("html-encode", input, ""), encoded);
    assert_eq!(transform("html-decode", encoded, ""), input);
    assert_eq!(
        transform("html-decode", "&#x1F642;&copy;&amp;lt;", ""),
        "🙂©&lt;"
    );
    assert!(run("html-encode", &"'".repeat(150000), "", None)
        .unwrap_err()
        .contains("768 KiB"));
}

fn jwt(payload: &str) -> String {
    format!(
        "eyJhbGciOiJIUzI1NiJ9.{}.c2ln",
        URL_SAFE_NO_PAD.encode(payload)
    )
}

#[test]
fn jwt_is_explicitly_unverified_and_expiry_is_in_seconds() {
    let result = transform("jwt-decode", &jwt(r#"{"sub":"豆角","exp":0}"#), "");
    for expected in [
        "未验证签名",
        "Header",
        "HS256",
        "Payload",
        "豆角",
        "Signature",
        "c2ln",
        "已过期",
        "1970-01-01",
    ] {
        assert!(result.contains(expected), "missing {expected} in {result}");
    }
    assert!(transform("jwt-decode", &jwt("{}"), "").contains("未声明 exp"));
    assert!(transform("jwt-decode", &jwt(r#"{"exp":4102444800}"#), "").contains("剩余"));
}

#[test]
fn jwt_malformed_tokens_do_not_expose_token_content_in_errors() {
    for bad in [
        "no-dots",
        "a.b.c",
        "e30.e30.$",
        &jwt("[]"),
        &jwt(r#"{"exp":"x"}"#),
        &jwt("not JSON"),
    ] {
        let err = run("jwt-decode", bad, "", None).unwrap_err();
        assert!(err.contains("JWT") && !err.contains(bad), "{err}");
    }
}
