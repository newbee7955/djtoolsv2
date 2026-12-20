use super::{key_edit, parameter};
#[test]
fn blank_parameters_are_omitted_and_invalid_values_block_submission() {
    assert_eq!(parameter::<f32>(" ", "温度").unwrap(), None);
    assert_eq!(parameter::<u32>(" 2048 ", "最大输出").unwrap(), Some(2048));
    assert!(parameter::<u64>("-12", "超时").is_err());
    assert!(parameter::<f32>("bad", "温度").is_err());
    assert!(parameter::<f32>("NaN", "温度").is_err());
    assert!(parameter::<f32>("1e9999", "Top P").is_err());
}
#[test]
fn blank_key_preserves_and_explicit_removal_cannot_override_a_replacement() {
    assert_eq!(key_edit("", false).unwrap(), None);
    assert_eq!(key_edit("", true).unwrap(), Some(String::new()));
    assert_eq!(
        key_edit(" replace ", false).unwrap(),
        Some("replace".into())
    );
    assert!(key_edit("replace", true).is_err());
}
