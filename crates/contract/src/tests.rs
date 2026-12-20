use super::*;
use std::io::Cursor;
#[test]
fn bounded_header() {
    for declared in [0u32, 1048577, u32::MAX] {
        assert!(read::<Message>(&mut &declared.to_le_bytes()[..])
            .unwrap_err()
            .to_string()
            .contains("frame size"));
    }
    assert!(read::<Message>(&mut &[10, 0, 0, 0, 123][..]).is_err());
}
#[test]
fn strict_message() {
    for bad in [
        r#"{"kind":"shell","body":{}}"#,
        r#"{"kind":"hello","body":{"nonce":"0","nonce":"1","major":1,"minor":0}}"#,
        r#"{"kind":"ready","body":{"nonce":"1","major":1,"minor":0,"admin":true}}"#,
    ] {
        let mut buf = Vec::new();
        buf.extend((bad.len() as u32).to_le_bytes());
        buf.extend(bad.as_bytes());
        assert!(read::<Message>(&mut Cursor::new(buf)).is_err());
    }
}
#[test]
fn order_version_and_correlation() {
    let mut buf = Vec::new();
    send(&mut buf, 3, Message::Shutdown).unwrap();
    assert!(receive(&mut &buf[..], 2).is_err());
    assert_eq!(receive(&mut &buf[..], 3).unwrap(), Message::Shutdown);
}
#[test]
fn profiles_are_isolated() {
    for bad in [
        "", "../dj", "D:", ".", "con", "NUL", " abc", "foo/bar", "abc.",
    ] {
        assert!(!valid_profile(bad), "{bad}");
    }
    assert!(valid_profile("dev-02"));
}
