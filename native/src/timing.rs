//! Only activated by the benchmark harness in a synthetic perf profile.
//! Never record arguments, filenames, credentials or user-provided content.
use std::{
    fs::OpenOptions,
    io::Write,
    time::{Instant, SystemTime, UNIX_EPOCH},
};
pub fn record(profile: &str, event: &'static str, start: Instant) {
    if !profile.starts_with("perf-")
        || std::env::var_os("DJ_BENCH_TIMING").as_deref() != Some(std::ffi::OsStr::new("1"))
    {
        return;
    }
    let Ok(root) = super::profile_dir(profile) else {
        return;
    };
    let pid = std::process::id();
    let end = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros();
    let micros = start.elapsed().as_micros();
    if let Ok(mut f) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(root.join(format!("timing-{pid}.tsv")))
    {
        let _ = writeln!(f, "{end}\t{event}\t{micros}");
    }
}
pub fn current(event: &'static str, start: Instant) {
    if let Ok(profile) = std::env::var("DOUJIAO_PROFILE") {
        record(&profile, event, start)
    }
}
