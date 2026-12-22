//! Ephemeral, loopback-only signed share for tests/perf/samba13.py.
#[cfg(feature = "test-server")]
fn main() -> std::io::Result<()> {
    use dj_smb2::mock::{MockSmbPolicy, MockSmbServer};
    use std::io::Write;
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("signed-fixture.txt"), b"example")?;
    let slow = std::env::args_os().nth(2).as_deref() == Some(std::ffi::OsStr::new("--slow"));
    if let Some(ffmpeg) = std::env::args_os().nth(1) {
        let ffmpeg = std::path::PathBuf::from(ffmpeg);
        assert!(ffmpeg.is_absolute());
        let synth = |input: &str, options: &[&str], name: &str| -> std::io::Result<()> {
            let result = std::process::Command::new(&ffmpeg)
                .args(["-nostdin", "-v", "error", "-f", "lavfi", "-i", input])
                .args(options)
                .arg(dir.path().join(name))
                .status()?;
            if !result.success() {
                return Err(std::io::Error::other("media generation failed"));
            }
            Ok(())
        };
        synth("color=red:size=320x180", &["-frames:v", "1"], "a-red.PNG")?;
        synth(
            "color=blue:size=320x180:duration=0.25",
            if slow {
                &["-c:v", "libx264", "-pix_fmt", "yuv420p"]
            } else {
                &["-c:v", "mpeg4"]
            },
            "b-blue.mp4",
        )?;
        std::fs::create_dir(dir.path().join("empty"))?;
        std::fs::write(dir.path().join("c-broken.jpg"), b"invalid image")?;
        for i in 0..44 {
            std::fs::copy(
                dir.path().join("a-red.PNG"),
                dir.path().join(format!("pic-{i:02}.png")),
            )?;
        }
        if slow {
            // Uncompressed PNG takes over three seconds at 64 KiB per 45 ms.
            std::fs::remove_file(dir.path().join("a-red.PNG"))?;
            synth(
                "color=red:size=1920x1080",
                &["-frames:v", "1", "-compression_level", "0"],
                "a-red.PNG",
            )?;
        }
        synth(
            "color=yellow:size=320x180",
            &["-frames:v", "1"],
            "z-last.png",
        )?;
    }
    let peer = MockSmbServer::start_with_read_delay(
        dir.path().to_owned(),
        MockSmbPolicy {
            allow_anonymous: false,
            require_signing: true,
            password: " demo fixture ".into(),
            ..Default::default()
        },
        std::time::Duration::from_millis(if slow { 45 } else { 0 }),
    )?;
    println!("{}", peer.port);
    std::io::stdout().flush()?;
    let _ = std::io::stdin().read_line(&mut String::new())?;
    Ok(())
}
#[cfg(not(feature = "test-server"))]
fn main() {
    eprintln!("Enable test-server for the loopback fixture");
}
