#![windows_subsystem = "windows"]
fn main() {
    if let Err(e) = dj_plugin_service::run_services() {
        eprintln!("{e:#}");
        std::process::exit(1);
    }
}
