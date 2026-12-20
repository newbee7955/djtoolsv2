//! Integration fixture. This binary is never packaged.
fn main() {
    if std::env::args().nth(1).is_some() {
        return;
    }
    let _ = dj_plugin_sdk::serve(
        "probe",
        "2.0.0",
        vec!["probe".into()],
        |_, input, extra, _| {
            let read = std::fs::read(input).is_ok();
            let write = std::fs::OpenOptions::new().write(true).open(input).is_ok();
            let network = std::net::TcpStream::connect_timeout(
                &extra.parse().unwrap(),
                std::time::Duration::from_millis(500),
            )
            .is_ok();
            let child = std::process::Command::new(std::env::current_exe().unwrap())
                .arg("fixture")
                .status()
                .is_ok();
            Ok(format!(
                "read={read};write={write};network={network};child={child}"
            ))
        },
        |_, _| Err("unsupported".to_owned()),
    );
}
