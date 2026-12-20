use dj_devtools_engine as engine;
fn main() {
    let version = if cfg!(feature = "candidate") {
        "2.0.1"
    } else {
        "2.0.0"
    };
    if dj_plugin_sdk::serve(
        "dev-toys",
        version,
        engine::actions()
            .into_iter()
            .map(|a| a.1.to_owned())
            .collect(),
        engine::run,
        |id, stream| engine::hash_reader(id, stream),
    )
    .is_err()
    {
        std::process::exit(1)
    }
}
