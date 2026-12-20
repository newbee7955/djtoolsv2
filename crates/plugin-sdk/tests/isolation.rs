use dj_supervisor::Worker;
use std::{net::TcpListener, path::Path};
#[test]
fn real_container_roundtrip_cancel_and_deny() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("private.txt");
    std::fs::write(&path, "fixture").unwrap();
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut worker = Worker::start(
        Path::new(env!("CARGO_BIN_EXE_dj-probe")),
        "probe",
        "2.0.0",
        1,
        &["probe".to_owned()],
    )
    .unwrap();
    assert_eq!(
        worker
            .run(
                "probe",
                path.to_str().unwrap(),
                &socket.local_addr().unwrap().to_string(),
                None
            )
            .unwrap()
            .unwrap(),
        "read=false;write=false;network=false;child=false"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "fixture");
    worker.kill().stop();
    assert!(worker.run("probe", "", "", None).is_err());
}
