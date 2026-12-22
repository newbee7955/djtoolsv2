#![windows_subsystem = "windows"]
#[path = "services/download.rs"]
mod download;
fn main() {
    if std::env::args().nth(1).as_deref() == Some("--plugin-fetch") {
        if let Err(error) = download::run() {
            eprintln!("{error:#}");
            std::process::exit(1);
        }
        return;
    }
    if let Err(e) = dj_plugin_service::run_services() {
        eprintln!("{e:#}");
        std::process::exit(1);
    }
}
