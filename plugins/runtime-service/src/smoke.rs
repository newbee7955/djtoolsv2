use super::*;
fn status(s: &mut Session, req: Request) -> Result<Box<dj_contract::Status>> {
    let Reply::Status { status, .. } = s.dispatch(req)? else {
        bail!("missing status")
    };
    Ok(status)
}
pub fn check(dir: &Path, key: VerifyingKey) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let mut s = Session::new(
        temp.path(),
        "acceptance",
        &dir.join("bundled"),
        key,
        Interrupt::default(),
    )?;
    let fresh = status(&mut s, Request::Status)?;
    ensure!(fresh.installed.is_none() && fresh.added.len() == 3);
    let install = |v: &str, digest: &str, approve: bool| Request::Install {
        version: v.into(),
        digest: digest.into(),
        approve,
    };
    ensure!(s
        .dispatch(install("2.0.0", "different-package", true))
        .is_err());
    ensure!(s.dispatch(install("2.0.0", &fresh.digest, false)).is_err());
    status(&mut s, install("2.0.0", &fresh.digest, true))?;
    let first = status(&mut s, Request::Open)?;
    ensure!(first.active);
    let input = |text: &str| Request::Run {
        action: "format-json".into(),
        input: text.into(),
        extra: String::new(),
        file: None,
    };
    let Reply::Output { receipt, value, .. } = s.dispatch(input(r#"{"a":1}"#))? else {
        bail!("missing output")
    };
    ensure!(value.contains('\n'));
    ensure!(s.dispatch(Request::Copy { receipt }).is_err());
    ensure!(matches!(
        s.dispatch(input(r#"{"a":}"#))?,
        Reply::Error { .. }
    ));
    status(
        &mut s,
        Request::Permissions {
            copy: true,
            files: true,
        },
    )?;
    let test = temp.path().join("test.bin");
    std::fs::write(&test, vec![8; 400000])?;
    use sha2::{Digest, Sha256};
    let Reply::Output { receipt, value, .. } = s.dispatch(Request::Run {
        action: "sha256".into(),
        input: String::new(),
        extra: String::new(),
        file: Some(test.to_string_lossy().into()),
    })?
    else {
        bail!("stream hash failed")
    };
    ensure!(value == hex::encode(Sha256::digest(vec![8; 400000])));
    ensure!(matches!(
        s.dispatch(Request::Copy { receipt })?,
        Reply::Clipboard { .. }
    ));
    ensure!(s.dispatch(Request::Copy { receipt }).is_err());
    ensure!(!status(&mut s, Request::Stop)?.active);
    ensure!(status(&mut s, Request::Open)?.active);
    status(
        &mut s,
        Request::Permissions {
            copy: false,
            files: true,
        },
    )?;
    let hash = |case: &str| Request::Run {
        action: "sha256".into(),
        input: String::new(),
        extra: case.into(),
        file: Some(test.to_string_lossy().into()),
    };
    ensure!(
        matches!(s.dispatch(hash("bad"))?, Reply::Error { .. }),
        "invalid hash case"
    );
    std::fs::write(&test, b"")?;
    let Reply::Output { value, .. } = s.dispatch(hash("upper"))? else {
        bail!("empty hash")
    };
    ensure!(value == hex::encode_upper(Sha256::digest([])), "upper hash");
    let qr = Request::Run {
        action: "qr-code".into(),
        input: "豆角".into(),
        extra: "M 240 #000000 #ffffff".into(),
        file: None,
    };
    let Reply::Output { receipt, .. } = s.dispatch(qr)? else {
        bail!("no qr")
    };
    let path = temp.path().join("code.png");
    let occupied = temp.path().join("existing.png");
    std::fs::write(&occupied, "unchanged")?;
    ensure!(s
        .dispatch(Request::Save {
            receipt,
            path: occupied.to_string_lossy().into()
        })
        .is_err());
    ensure!(std::fs::read_to_string(occupied)? == "unchanged");
    s.dispatch(Request::Save {
        receipt,
        path: path.to_string_lossy().into(),
    })?;
    ensure!(std::fs::read(path)?.starts_with(b"\x89PNG"));
    ensure!(s
        .dispatch(Request::Save {
            receipt,
            path: temp.path().join("replay.png").to_string_lossy().into()
        })
        .is_err());
    let candidate = status(&mut s, Request::Status)?;
    ensure!(candidate.added.is_empty());
    ensure!(!status(&mut s, install("2.0.1", &candidate.digest, false))?.allow_files);
    ensure!(
        status(&mut s, Request::Rollback)?
            .installed
            .unwrap()
            .version
            == "2.0.0"
    );
    status(&mut s, Request::Enable { on: false })?;
    ensure!(s.dispatch(Request::Open).is_err());
    drop(s);
    let mut s = Session::new(
        temp.path(),
        "acceptance",
        &dir.join("bundled"),
        key,
        Interrupt::default(),
    )?;
    ensure!(!status(&mut s, Request::Status)?.enabled);
    status(&mut s, Request::Enable { on: true })?;
    ensure!(status(&mut s, Request::Uninstall)?.installed.is_none());
    Ok(())
}
