use dj_supervisor::*;
#[test]
fn refuses_invalid_executable() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("worker.exe");
    std::fs::write(&file, b"invalid executable").unwrap();
    assert!(Worker::start(&file, "dev-toys", "2.0.0", 1, &[]).is_err());
}
