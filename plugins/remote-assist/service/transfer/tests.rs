use super::*;
use clipboard::{
    platform::{LAST, SOURCE},
    Payload,
};
use std::fs;

struct Side {
    state: Transfers,
    v: View,
    folder: tempfile::TempDir,
}
impl Side {
    fn new() -> Result<Self> {
        Ok(Self {
            state: Transfers::default(),
            v: View {
                control: true,
                phase: "connected".into(),
                session: "synthetic".into(),
                ..Default::default()
            },
            folder: tempfile::tempdir()?,
        })
    }
    fn cmd(&mut self, op: Op) -> Result<()> {
        self.state.command(op, &mut self.v)
    }
    fn set(&mut self, mask: u8) -> Result<()> {
        self.cmd(Op::Options {
            files: mask & RECEIVING != 0,
            folder: self.folder.path().display().to_string(),
            text: mask & TEXT != 0,
            images: mask & IMAGE != 0,
            paths: mask & PATHS != 0,
        })
    }
    fn send(&mut self, to: &mut Side) -> Result<usize> {
        let mut packets = vec![];
        self.state.poll(&mut self.v, |lane, data| {
            assert!(data.len() <= 16384);
            packets.push((lane, data));
            true
        })?;
        let n = packets.len();
        assert!(n <= 8);
        for (lane, data) in packets {
            to.state.incoming(lane, &data, &mut to.v)?;
        }
        Ok(n)
    }
    fn file(&self, name: &str, len: usize) -> Result<String> {
        let file = self.folder.path().join(name);
        let contents = (0..len).map(|i| (i % 251) as u8).collect::<Vec<_>>();
        fs::write(&file, contents)?;
        Ok(file.display().to_string())
    }
    fn count(&self) -> Result<usize> {
        Ok(self.folder.path().read_dir()?.count())
    }
}
fn negotiate(a: &mut Side, b: &mut Side, mask: u8) -> Result<()> {
    a.set(mask)?;
    b.set(mask)?;
    a.send(b)?;
    b.send(a)?;
    Ok(())
}
fn exchange(a: &mut Side, b: &mut Side) -> Result<()> {
    for _ in 0..80 {
        if a.send(b)? + b.send(a)? == 0 {
            return Ok(());
        }
    }
    bail!("transfer did not become idle")
}
#[test]
fn scopes_and_safe_names() -> Result<()> {
    for name in [
        "..",
        "/abs",
        "foo:bar",
        "D:\\abs",
        "a/b",
        "CON.txt",
        "NUL",
        "lpt1",
        "COM9.cfg",
        "a.",
        "a\u{202e}b",
        "prn ",
        "x\0",
    ] {
        assert!(filename(name).is_err(), "{name}");
    }
    filename("你好 1.txt")?;
    let mut a = Side::new()?;
    assert!(a.cmd(Op::SendClipboard).is_err());
    assert!(a.cmd(Op::Send(vec![a.file("a.txt", 1)?])).is_err());
    a.v.control = false;
    assert!(a.set(15).is_err());
    a.v.control = true;
    a.v.phase.clear();
    assert!(a.set(15).is_err());
    a.v.phase = "connected".into();
    a.v.session = "other".into();
    assert!(a.set(15).is_err());
    assert_eq!(a.state.local, 0);
    Ok(())
}
#[test]
fn consent_backpressure_roundtrip_and_refusal() -> Result<()> {
    let (mut a, mut b) = (Side::new()?, Side::new()?);
    b.set(RECEIVING)?;
    b.send(&mut a)?;
    let data = a.file("样本.bin", 32 * STEP + 113)?;
    let empty = a.file("empty.txt", 0)?;
    let denied = a.file("reject.txt", 32)?;
    a.cmd(Op::Send(vec![data.clone(), empty, denied]))?;
    a.send(&mut b)?;
    assert_eq!(b.count()?, 0);
    assert_eq!(a.send(&mut b)?, 0);
    let ids =
        b.v.transfers
            .iter()
            .map(|t| {
                assert!(t.ask);
                t.id.clone()
            })
            .collect::<Vec<_>>();
    b.cmd(Op::Decide(ids[0].clone(), true))?;
    b.cmd(Op::Decide(ids[1].clone(), true))?;
    b.cmd(Op::Decide(ids[2].clone(), false))?;
    b.send(&mut a)?;
    let mut rejected = None;
    a.state.poll(&mut a.v, |lane, bytes| {
        rejected = Some((lane, bytes));
        false
    })?;
    assert_eq!(a.v.transfers[0].done, 0);
    let mut retry = None;
    a.state.poll(&mut a.v, |lane, bytes| {
        retry = Some((lane, bytes));
        false
    })?;
    assert_eq!(retry, rejected);
    exchange(&mut a, &mut b)?;
    assert_eq!(b.count()?, 2);
    assert_eq!(fs::read(data)?, fs::read(b.folder.path().join("样本.bin"))?);
    assert_eq!(fs::metadata(b.folder.path().join("empty.txt"))?.len(), 0);
    assert!(a
        .v
        .transfers
        .iter()
        .chain(b.v.transfers.iter())
        .all(|t| t.terminal));
    assert!(a.v.transfers[2].status.contains("拒绝"));
    a.cmd(Op::ClearTransfers)?;
    assert!(a.v.transfers.is_empty());
    Ok(())
}
#[test]
fn cancelled_disconnected_and_corrupt_files_leave_no_result() -> Result<()> {
    for scenario in [
        "cancel",
        "disconnect",
        "revoke",
        "hash",
        "offset",
        "timeout",
    ] {
        let (mut a, mut b) = (Side::new()?, Side::new()?);
        negotiate(&mut a, &mut b, RECEIVING)?;
        let file = a.file("part.bin", STEP * 24)?;
        a.cmd(Op::Send(vec![file]))?;
        a.send(&mut b)?;
        let id = b.v.transfers[0].id.clone();
        b.cmd(Op::Decide(id.clone(), true))?;
        b.send(&mut a)?;
        a.send(&mut b)?;
        assert_eq!(b.count()?, 1);
        assert!(!b.folder.path().join("part.bin").exists());
        let n = id.parse::<u64>()?;
        match scenario {
            "cancel" => {
                a.cmd(Op::Cancel(id))?;
                a.send(&mut b)?;
            }
            "disconnect" => {
                b.state = Transfers::default();
            }
            "revoke" => b.set(0)?,
            "hash" => {
                let bad = serde_json::to_vec(&Packet::End(n, [0; 32]))?;
                assert!(b.state.incoming(FILE, &bad, &mut b.v).is_err());
            }
            "offset" => {
                let mut data = vec![0];
                data.extend(n.to_be_bytes());
                data.extend(0u64.to_be_bytes());
                data.push(1);
                b.state.incoming(FILE, &data, &mut b.v)?;
            }
            "timeout" => {
                b.state.jobs.get_mut(&n).unwrap().stamp = Instant::now() - Duration::from_secs(181);
                b.send(&mut a)?;
            }
            _ => unreachable!(),
        }
        assert_eq!(b.count()?, 0, "{scenario}");
    }
    Ok(())
}
#[test]
fn no_clobber_or_unsolicited_content() -> Result<()> {
    let (mut a, mut b) = (Side::new()?, Side::new()?);
    let push = |id, name: &str| {
        serde_json::to_vec(&Packet::Offer {
            id,
            kind: Kind::File,
            name: name.into(),
            size: 20,
        })
    };
    b.state.incoming(FILE, &push(88, "a.txt")?, &mut b.v)?;
    assert!(b.v.transfers.is_empty());
    negotiate(&mut a, &mut b, RECEIVING)?;
    b.state.incoming(FILE, &push(89, "../a.txt")?, &mut b.v)?;
    assert_eq!(b.count()?, 0);
    let prev = b.file("same", 8)?;
    a.cmd(Op::Send(vec![a.file("same", 1024)?]))?;
    a.send(&mut b)?;
    let id = b.v.transfers[0].id.clone();
    assert!(b.cmd(Op::Decide(id, true)).is_err());
    assert_eq!(fs::read(prev)?.len(), 8);
    assert!(b.state.jobs.is_empty());
    Ok(())
}
#[test]
fn explicit_clipboard_transfer_independent_permissions_and_no_echo() -> Result<()> {
    let (mut a, mut b) = (Side::new()?, Side::new()?);
    let phrase = "内容\n".repeat(7000);
    SOURCE.with(|s| s.replace(Some(Payload::Data(Kind::Text, phrase.as_bytes().to_vec()))));
    a.set(TEXT)?;
    a.send(&mut b)?;
    assert!(a.cmd(Op::SendClipboard).is_err());
    b.set(IMAGE)?;
    b.send(&mut a)?;
    assert!(a.cmd(Op::SendClipboard).is_err());
    b.set(TEXT)?;
    b.send(&mut a)?;
    assert_eq!(a.send(&mut b)?, 0);
    a.cmd(Op::SendClipboard)?;
    exchange(&mut a, &mut b)?;
    let (format, bytes) = LAST.with(|s| s.take()).unwrap();
    assert_eq!(format, 13);
    assert_eq!(
        bytes,
        phrase
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>()
    );
    assert_eq!(b.send(&mut a)?, 0);
    negotiate(&mut a, &mut b, IMAGE)?;
    let data = vec![1, 0, 0, 0, 1, 0, 0, 0, 0, 50, 100];
    SOURCE.with(|s| s.replace(Some(Payload::Data(Kind::Image, data))));
    b.cmd(Op::SendClipboard)?;
    exchange(&mut a, &mut b)?;
    assert_eq!(LAST.with(|s| s.take()).unwrap().0, 8);
    negotiate(&mut a, &mut b, PATHS | RECEIVING)?;
    let path = a.file("payload.txt", 32000)?;
    SOURCE.with(|s| s.replace(Some(Payload::Paths(vec![path]))));
    a.cmd(Op::SendClipboard)?;
    exchange(&mut a, &mut b)?;
    assert!(LAST.with(|s| s.take()).is_none());
    assert_eq!(b.count()?, 0);
    let pending = b.v.transfers.last().unwrap();
    assert!(pending.ask);
    b.cmd(Op::Decide(pending.id.clone(), true))?;
    exchange(&mut a, &mut b)?;
    assert_eq!(LAST.with(|s| s.take()).unwrap().0, 15);
    assert_eq!(b.count()?, 1);
    Ok(())
}
