//! In-process TCP loopback SMB2 server backed by a temp directory for isolated tests.
use crate::{
    md4::md4,
    ntlm::{decode_utf16le, utf16le},
    signing::{
        derive_smb311_signing_key, derive_smb3_signing_key, sign_smb2_packet, sign_smb3_packet,
        update_preauth_hash, verify_smb3_signature,
    },
    spnego::extract_ntlm_payload,
    wire::*,
};
use hmac::{Hmac, Mac};
use md5::Md5;
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, UNIX_EPOCH},
};

type HmacMd5 = Hmac<Md5>;

#[derive(Clone)]
pub struct MockSmbPolicy {
    pub share: String,
    pub username: String,
    pub password: String,
    pub allow_anonymous: bool,
    pub denied_names: Vec<String>,
    pub require_signing: bool,
}

impl Default for MockSmbPolicy {
    fn default() -> Self {
        Self {
            share: "share".into(),
            username: "tester".into(),
            password: "secret".into(),
            allow_anonymous: true,
            denied_names: vec!["forbidden.txt".into()],
            require_signing: true,
        }
    }
}

pub struct MockSmbServer {
    pub port: u16,
    pub root: PathBuf,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl MockSmbServer {
    pub fn start(root: PathBuf, policy: MockSmbPolicy) -> std::io::Result<Self> {
        Self::start_impl(root, policy, Duration::ZERO, DIALECT_SMB2_1)
    }

    pub fn start_with_read_delay(
        root: PathBuf,
        policy: MockSmbPolicy,
        delay: Duration,
    ) -> std::io::Result<Self> {
        Self::start_impl(root, policy, delay, DIALECT_SMB2_1)
    }

    pub fn start_with_dialect(
        root: PathBuf,
        policy: MockSmbPolicy,
        dialect: u16,
    ) -> std::io::Result<Self> {
        Self::start_impl(root, policy, Duration::ZERO, dialect)
    }

    fn start_impl(
        root: PathBuf,
        policy: MockSmbPolicy,
        delay: Duration,
        dialect: u16,
    ) -> std::io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = stop.clone();
        let root_clone = root.clone();
        let worker = thread::spawn(move || {
            let mut conns = Vec::new();
            while !stop_flag.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let r = root_clone.clone();
                        let p = policy.clone();
                        let s = stop_flag.clone();
                        conns.push(thread::spawn(move || {
                            handle_client(stream, r, p, s, delay, dialect)
                        }));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
            for c in conns {
                let _ = c.join();
            }
        });
        Ok(Self {
            port,
            root,
            stop,
            worker: Some(worker),
        })
    }
}

impl Drop for MockSmbServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}

enum OpenObj {
    Dir(PathBuf),
    File(File),
}

fn unix_to_filetime(t: std::time::SystemTime) -> u64 {
    let ms = t.duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
    (ms + 11_644_473_600_000) * 10_000
}

enum FrameOutcome {
    Frame(Vec<u8>),
    Timeout,
    Closed,
}

fn read_frame(stream: &mut TcpStream) -> FrameOutcome {
    let mut hdr = [0u8; 4];
    match stream.read_exact(&mut hdr) {
        Ok(()) => {}
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
            ) =>
        {
            return FrameOutcome::Timeout;
        }
        Err(_) => return FrameOutcome::Closed,
    }
    let len = u32::from_be_bytes([0, hdr[1], hdr[2], hdr[3]]) as usize;
    let mut buf = vec![0u8; len];
    if stream.read_exact(&mut buf).is_err() {
        return FrameOutcome::Closed;
    }
    FrameOutcome::Frame(buf)
}

fn write_frame(
    stream: &mut TcpStream,
    mut pkt: Vec<u8>,
    key: Option<&[u8; 16]>,
    dialect: u16,
) -> bool {
    if let Some(k) = key {
        if dialect >= DIALECT_SMB3_0 {
            sign_smb3_packet(k, &mut pkt);
        } else {
            sign_smb2_packet(k, &mut pkt);
        }
    }
    let len = pkt.len() as u32;
    let mut out = Vec::with_capacity(4 + pkt.len());
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(&pkt);
    stream.write_all(&out).is_ok()
}

fn make_resp_hdr(req: &[u8], status: u32, session_id: u64, tree_id: u32) -> Vec<u8> {
    let mut h = vec![0u8; 64];
    h[0..4].copy_from_slice(&SMB2_MAGIC);
    h[4..6].copy_from_slice(&64u16.to_le_bytes());
    h[8..12].copy_from_slice(&status.to_le_bytes());
    h[12..14].copy_from_slice(&req[12..14]);
    let granted = u16::from_le_bytes(req[14..16].try_into().unwrap()).clamp(1, 128);
    h[14..16].copy_from_slice(&granted.to_le_bytes());
    h[16..20].copy_from_slice(&FLAG_SERVER_TO_REDIR.to_le_bytes());
    h[24..32].copy_from_slice(&req[24..32]);
    h[36..40].copy_from_slice(&tree_id.to_le_bytes());
    h[40..48].copy_from_slice(&session_id.to_le_bytes());
    h
}

fn safe_join(root: &Path, rel: &str) -> Option<PathBuf> {
    let mut p = root.to_path_buf();
    if rel.is_empty() {
        return Some(p);
    }
    for seg in rel.split('\\') {
        if seg.is_empty() || seg == "." || seg == ".." || seg.contains('/') {
            return None;
        }
        p.push(seg);
    }
    Some(p)
}

fn handle_client(
    mut stream: TcpStream,
    root: PathBuf,
    policy: MockSmbPolicy,
    stop: Arc<AtomicBool>,
    delay: Duration,
    dialect: u16,
) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let challenge = [0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88];
    let mut session_id = 0u64;
    let mut tree_id = 0u32;
    let mut preauth_hash = [0u8; 64];
    let mut derived_key: Option<[u8; 16]> = None;
    let mut session_key: Option<[u8; 16]> = None;
    let mut is_guest = false;
    let mut handles: HashMap<[u8; 16], (PathBuf, OpenObj)> = HashMap::new();
    let mut dir_listed: HashMap<[u8; 16], bool> = HashMap::new();
    let mut next_fid = 1u64;

    while !stop.load(Ordering::Acquire) {
        let req = match read_frame(&mut stream) {
            FrameOutcome::Frame(pkt) => pkt,
            FrameOutcome::Timeout => continue,
            FrameOutcome::Closed => break,
        };
        if req.len() < 64 || req[0..4] != SMB2_MAGIC {
            break;
        }
        let cmd = u16::from_le_bytes(req[12..14].try_into().unwrap());
        let sign_key = if cmd == CMD_SESSION_SETUP || cmd == CMD_NEGOTIATE {
            None
        } else {
            session_key.as_ref()
        };

        if cmd != CMD_NEGOTIATE
            && cmd != CMD_SESSION_SETUP
            && cmd != CMD_TREE_CONNECT
            && dialect >= DIALECT_SMB3_0
            && policy.require_signing
            && !is_guest
        {
            let req_flags = u32::from_le_bytes(req[16..20].try_into().unwrap());
            let sig_ok = req_flags & FLAG_SIGNED != 0
                && session_key
                    .as_ref()
                    .is_some_and(|k| verify_smb3_signature(k, &req));
            if !sig_ok {
                let mut r = make_resp_hdr(&req, STATUS_ACCESS_DENIED, session_id, tree_id);
                r.resize(72, 0);
                let _ = write_frame(&mut stream, r, sign_key, dialect);
                continue;
            }
        }

        match cmd {
            CMD_NEGOTIATE => {
                let req_caps = if req.len() >= 76 {
                    u32::from_le_bytes(req[72..76].try_into().unwrap())
                } else {
                    0
                };
                let mut r = make_resp_hdr(&req, STATUS_SUCCESS, 0, 0);
                r.resize(128, 0);
                r[64..66].copy_from_slice(&65u16.to_le_bytes());
                let sec_mode: u16 = if policy.require_signing { 3 } else { 1 };
                r[66..68].copy_from_slice(&sec_mode.to_le_bytes());
                r[68..70].copy_from_slice(&dialect.to_le_bytes());
                if req_caps & CAP_LARGE_MTU != 0 {
                    r[88..92].copy_from_slice(&CAP_LARGE_MTU.to_le_bytes());
                    r[92..96].copy_from_slice(&1_048_576u32.to_le_bytes());
                    r[96..100].copy_from_slice(&1_048_576u32.to_le_bytes());
                    r[100..104].copy_from_slice(&1_048_576u32.to_le_bytes());
                } else {
                    r[92..96].copy_from_slice(&65536u32.to_le_bytes());
                    r[96..100].copy_from_slice(&65536u32.to_le_bytes());
                    r[100..104].copy_from_slice(&65536u32.to_le_bytes());
                }
                if dialect == DIALECT_SMB3_1_1 {
                    r[70..72].copy_from_slice(&1u16.to_le_bytes());
                    r[124..128].copy_from_slice(&128u32.to_le_bytes());
                    r.extend_from_slice(&NEG_CTX_PREAUTH_INTEGRITY.to_le_bytes());
                    r.extend_from_slice(&38u16.to_le_bytes());
                    r.extend_from_slice(&0u32.to_le_bytes());
                    r.extend_from_slice(&1u16.to_le_bytes());
                    r.extend_from_slice(&32u16.to_le_bytes());
                    r.extend_from_slice(&PREAUTH_HASH_SHA512.to_le_bytes());
                    r.extend_from_slice(&[0xA5u8; 32]);
                    preauth_hash = update_preauth_hash(&[0u8; 64], &req);
                    preauth_hash = update_preauth_hash(&preauth_hash, &r);
                }
                if !write_frame(&mut stream, r, None, dialect) {
                    break;
                }
            }
            CMD_SESSION_SETUP => {
                let sec_off = u16::from_le_bytes(req[76..78].try_into().unwrap()) as usize;
                let sec_len = u16::from_le_bytes(req[78..80].try_into().unwrap()) as usize;
                let blob = &req[sec_off..sec_off + sec_len];
                let Ok(ntlm) = extract_ntlm_payload(blob) else {
                    let r = make_resp_hdr(&req, STATUS_LOGON_FAILURE, 0, 0);
                    let _ = write_frame(&mut stream, r, None, dialect);
                    continue;
                };
                let msg_type = u32::from_le_bytes(ntlm[8..12].try_into().unwrap());
                if msg_type == 1 {
                    session_id = 0x1001;
                    let target_u16 = utf16le("DOUJIAO");
                    let mut type2 = vec![0u8; 48 + target_u16.len()];
                    type2[0..8].copy_from_slice(b"NTLMSSP\0");
                    type2[8..12].copy_from_slice(&2u32.to_le_bytes());
                    type2[12..14].copy_from_slice(&(target_u16.len() as u16).to_le_bytes());
                    type2[14..16].copy_from_slice(&(target_u16.len() as u16).to_le_bytes());
                    type2[16..20].copy_from_slice(&48u32.to_le_bytes());
                    type2[20..24].copy_from_slice(&0x0088_8205u32.to_le_bytes());
                    type2[24..32].copy_from_slice(&challenge);
                    type2[48..].copy_from_slice(&target_u16);

                    let mut r = make_resp_hdr(&req, STATUS_MORE_PROCESSING_REQUIRED, session_id, 0);
                    r.extend_from_slice(&9u16.to_le_bytes());
                    r.extend_from_slice(&0u16.to_le_bytes());
                    r.extend_from_slice(&72u16.to_le_bytes());
                    r.extend_from_slice(&(type2.len() as u16).to_le_bytes());
                    r.extend_from_slice(&type2);
                    if dialect == DIALECT_SMB3_1_1 {
                        preauth_hash = update_preauth_hash(&preauth_hash, &req);
                        preauth_hash = update_preauth_hash(&preauth_hash, &r);
                    }
                    if !write_frame(&mut stream, r, None, dialect) {
                        break;
                    }
                } else if msg_type == 3 {
                    let nt_len = u16::from_le_bytes(ntlm[20..22].try_into().unwrap()) as usize;
                    let nt_off = u32::from_le_bytes(ntlm[24..28].try_into().unwrap()) as usize;
                    let dom_len = u16::from_le_bytes(ntlm[28..30].try_into().unwrap()) as usize;
                    let dom_off = u32::from_le_bytes(ntlm[32..36].try_into().unwrap()) as usize;
                    let user_len = u16::from_le_bytes(ntlm[36..38].try_into().unwrap()) as usize;
                    let user_off = u32::from_le_bytes(ntlm[40..44].try_into().unwrap()) as usize;
                    let user = decode_utf16le(&ntlm[user_off..user_off + user_len]);
                    let dom = decode_utf16le(&ntlm[dom_off..dom_off + dom_len]);

                    let (ok, sess_flags, key) = if user.is_empty() && nt_len == 0 {
                        (policy.allow_anonymous, 0x0001u16, None)
                    } else if user == policy.username && nt_len >= 16 {
                        // Verify the transmitted identity even when the advertised
                        // server name is non-empty and this is a NAS local account.
                        let target = &dom;
                        let ntlm_hash = md4(&utf16le(&policy.password));
                        let mut mac1 = <HmacMd5 as Mac>::new_from_slice(&ntlm_hash).unwrap();
                        mac1.update(&utf16le(&format!("{}{}", user.to_uppercase(), target)));
                        let ntlmv2_hash: [u8; 16] = mac1.finalize().into_bytes().into();

                        let mut mac2 = <HmacMd5 as Mac>::new_from_slice(&ntlmv2_hash).unwrap();
                        mac2.update(&challenge);
                        mac2.update(&ntlm[nt_off + 16..nt_off + nt_len]);
                        let expected_proof: [u8; 16] = mac2.finalize().into_bytes().into();
                        if expected_proof == ntlm[nt_off..nt_off + 16] {
                            let mut mac3 = <HmacMd5 as Mac>::new_from_slice(&ntlmv2_hash).unwrap();
                            mac3.update(&expected_proof);
                            let sk: [u8; 16] = mac3.finalize().into_bytes().into();
                            (true, 0u16, Some(sk))
                        } else {
                            (false, 0, None)
                        }
                    } else {
                        (false, 0, None)
                    };

                    if !ok {
                        let mut r = make_resp_hdr(&req, STATUS_LOGON_FAILURE, session_id, 0);
                        r.extend_from_slice(&9u16.to_le_bytes());
                        r.extend_from_slice(&[0u8; 6]);
                        let _ = write_frame(&mut stream, r, None, dialect);
                        continue;
                    }
                    is_guest = (sess_flags & 0x0001 != 0) || key.is_none();
                    if dialect == DIALECT_SMB3_1_1 {
                        preauth_hash = update_preauth_hash(&preauth_hash, &req);
                        derived_key = key.map(|sk| derive_smb311_signing_key(&sk, &preauth_hash));
                    } else if dialect >= DIALECT_SMB3_0 {
                        derived_key = key.map(|sk| derive_smb3_signing_key(&sk));
                    } else {
                        derived_key = key;
                    }
                    session_key = if policy.require_signing {
                        derived_key
                    } else {
                        None
                    };
                    let mut r = make_resp_hdr(&req, STATUS_SUCCESS, session_id, 0);
                    r.extend_from_slice(&9u16.to_le_bytes());
                    r.extend_from_slice(&sess_flags.to_le_bytes());
                    r.extend_from_slice(&0u32.to_le_bytes());
                    let resp_sign_key = if dialect == DIALECT_SMB3_1_1 && !is_guest {
                        derived_key.as_ref()
                    } else {
                        None
                    };
                    if !write_frame(&mut stream, r, resp_sign_key, dialect) {
                        break;
                    }
                }
            }
            CMD_TREE_CONNECT => {
                let tc_sign_key = if dialect == DIALECT_SMB3_1_1 && !is_guest {
                    let req_flags = u32::from_le_bytes(req[16..20].try_into().unwrap());
                    let sig_ok = req_flags & FLAG_SIGNED != 0
                        && derived_key
                            .as_ref()
                            .is_some_and(|k| verify_smb3_signature(k, &req));
                    if !sig_ok {
                        let mut r = make_resp_hdr(&req, STATUS_ACCESS_DENIED, session_id, 0);
                        r.extend_from_slice(&9u16.to_le_bytes());
                        r.extend_from_slice(&[0u8; 6]);
                        let _ = write_frame(&mut stream, r, derived_key.as_ref(), dialect);
                        continue;
                    }
                    derived_key.as_ref()
                } else {
                    sign_key
                };
                let path_off = u16::from_le_bytes(req[68..70].try_into().unwrap()) as usize;
                let path_len = u16::from_le_bytes(req[70..72].try_into().unwrap()) as usize;
                let unc = decode_utf16le(&req[path_off..path_off + path_len]);
                let share_part = unc.rsplit('\\').next().unwrap_or("");
                if !share_part.eq_ignore_ascii_case(&policy.share) {
                    let mut r = make_resp_hdr(&req, STATUS_BAD_NETWORK_NAME, session_id, 0);
                    r.extend_from_slice(&9u16.to_le_bytes());
                    r.extend_from_slice(&[0u8; 6]);
                    let _ = write_frame(&mut stream, r, tc_sign_key, dialect);
                    continue;
                }
                tree_id = 1;
                let mut r = make_resp_hdr(&req, STATUS_SUCCESS, session_id, tree_id);
                r.extend_from_slice(&16u16.to_le_bytes());
                r.extend_from_slice(&[1, 0, 0, 0]);
                r.extend_from_slice(&0u64.to_le_bytes());
                r.extend_from_slice(&0x001F_01FFu32.to_le_bytes());
                if !write_frame(&mut stream, r, tc_sign_key, dialect) {
                    break;
                }
            }
            CMD_CREATE => {
                let disp = u32::from_le_bytes(req[100..104].try_into().unwrap());
                let opts = u32::from_le_bytes(req[104..108].try_into().unwrap());
                let name_off = u16::from_le_bytes(req[108..110].try_into().unwrap()) as usize;
                let name_len = u16::from_le_bytes(req[110..112].try_into().unwrap()) as usize;
                let rel = if name_len > 0 {
                    decode_utf16le(&req[name_off..name_off + name_len])
                } else {
                    String::new()
                };
                if policy
                    .denied_names
                    .iter()
                    .any(|d| d.eq_ignore_ascii_case(&rel))
                {
                    let mut r = make_resp_hdr(&req, STATUS_ACCESS_DENIED, session_id, tree_id);
                    r.resize(72, 0);
                    let _ = write_frame(&mut stream, r, sign_key, dialect);
                    continue;
                }
                let Some(full) = safe_join(&root, &rel) else {
                    let mut r =
                        make_resp_hdr(&req, STATUS_OBJECT_NAME_NOT_FOUND, session_id, tree_id);
                    r.resize(72, 0);
                    let _ = write_frame(&mut stream, r, sign_key, dialect);
                    continue;
                };

                let is_dir_req = opts & FILE_DIRECTORY_FILE != 0;
                let res: std::result::Result<(OpenObj, u64, u32, u64), u32> =
                    if disp == FILE_CREATE && is_dir_req {
                        if full.exists() {
                            Err(STATUS_OBJECT_NAME_COLLISION)
                        } else if fs::create_dir(&full).is_ok() {
                            Ok((OpenObj::Dir(full.clone()), 0, FILE_ATTRIBUTE_DIRECTORY, 0))
                        } else {
                            Err(STATUS_OBJECT_PATH_NOT_FOUND)
                        }
                    } else if disp == FILE_CREATE {
                        if full.exists() {
                            Err(STATUS_OBJECT_NAME_COLLISION)
                        } else if let Ok(f) = OpenOptions::new()
                            .read(true)
                            .write(true)
                            .create_new(true)
                            .open(&full)
                        {
                            Ok((OpenObj::File(f), 0, FILE_ATTRIBUTE_NORMAL, 0))
                        } else {
                            Err(STATUS_ACCESS_DENIED)
                        }
                    } else if disp == FILE_OVERWRITE_IF {
                        if let Ok(f) = OpenOptions::new()
                            .read(true)
                            .write(true)
                            .create(true)
                            .truncate(true)
                            .open(&full)
                        {
                            Ok((OpenObj::File(f), 0, FILE_ATTRIBUTE_NORMAL, 0))
                        } else {
                            Err(STATUS_ACCESS_DENIED)
                        }
                    } else if !full.exists() {
                        Err(STATUS_OBJECT_NAME_NOT_FOUND)
                    } else if full.is_dir() {
                        let m = fs::metadata(&full).unwrap();
                        let mtime = unix_to_filetime(m.modified().unwrap_or(UNIX_EPOCH));
                        Ok((
                            OpenObj::Dir(full.clone()),
                            0,
                            FILE_ATTRIBUTE_DIRECTORY,
                            mtime,
                        ))
                    } else if is_dir_req {
                        Err(STATUS_NOT_A_DIRECTORY)
                    } else {
                        let m = fs::metadata(&full).unwrap();
                        let mtime = unix_to_filetime(m.modified().unwrap_or(UNIX_EPOCH));
                        let f = OpenOptions::new()
                            .read(true)
                            .write(true)
                            .open(&full)
                            .or_else(|_| File::open(&full));
                        match f {
                            Ok(file) => {
                                Ok((OpenObj::File(file), m.len(), FILE_ATTRIBUTE_NORMAL, mtime))
                            }
                            Err(_) => Err(STATUS_ACCESS_DENIED),
                        }
                    };

                match res {
                    Ok((obj, size, attrs, mtime)) => {
                        let mut fid = [0u8; 16];
                        fid[0..8].copy_from_slice(&next_fid.to_le_bytes());
                        next_fid += 1;
                        handles.insert(fid, (full, obj));
                        let mut r = make_resp_hdr(&req, STATUS_SUCCESS, session_id, tree_id);
                        r.resize(152, 0);
                        r[64..66].copy_from_slice(&89u16.to_le_bytes());
                        r[72..80].copy_from_slice(&mtime.to_le_bytes());
                        r[88..96].copy_from_slice(&mtime.to_le_bytes());
                        r[96..104].copy_from_slice(&mtime.to_le_bytes());
                        r[112..120].copy_from_slice(&size.to_le_bytes());
                        r[120..124].copy_from_slice(&attrs.to_le_bytes());
                        r[128..144].copy_from_slice(&fid);
                        if !write_frame(&mut stream, r, sign_key, dialect) {
                            break;
                        }
                    }
                    Err(st) => {
                        let mut r = make_resp_hdr(&req, st, session_id, tree_id);
                        r.resize(72, 0);
                        let _ = write_frame(&mut stream, r, sign_key, dialect);
                    }
                }
            }
            CMD_QUERY_DIRECTORY => {
                let fid: [u8; 16] = req[72..88].try_into().unwrap();
                let flags = req[67];
                if flags & 0x01 != 0 {
                    dir_listed.insert(fid, false);
                }
                if *dir_listed.get(&fid).unwrap_or(&false) {
                    let mut r = make_resp_hdr(&req, STATUS_NO_MORE_FILES, session_id, tree_id);
                    r.resize(72, 0);
                    let _ = write_frame(&mut stream, r, sign_key, dialect);
                    continue;
                }
                dir_listed.insert(fid, true);
                let Some((_, OpenObj::Dir(dir))) = handles.get(&fid) else {
                    let mut r = make_resp_hdr(&req, STATUS_NOT_A_DIRECTORY, session_id, tree_id);
                    r.resize(72, 0);
                    let _ = write_frame(&mut stream, r, sign_key, dialect);
                    continue;
                };
                let mut items_buf = Vec::new();
                let mut rows: Vec<(String, u64, u32, u64)> = Vec::new();
                if let Ok(rd) = fs::read_dir(dir) {
                    for e in rd.flatten() {
                        let name = e.file_name().to_string_lossy().into_owned();
                        if let Ok(m) = e.metadata() {
                            let is_d = m.is_dir();
                            let sz = if is_d { 0 } else { m.len() };
                            let at = if is_d {
                                FILE_ATTRIBUTE_DIRECTORY
                            } else {
                                FILE_ATTRIBUTE_NORMAL
                            };
                            let mt = unix_to_filetime(m.modified().unwrap_or(UNIX_EPOCH));
                            rows.push((name, sz, at, mt));
                        }
                    }
                }
                let count = rows.len();
                for (idx, (name, sz, at, mt)) in rows.into_iter().enumerate() {
                    let name_u16 = utf16le(&name);
                    let raw_len = 104 + name_u16.len();
                    let padded = (raw_len + 7) & !7;
                    let next_off = if idx + 1 == count {
                        0u32
                    } else {
                        padded as u32
                    };
                    let mut ent = vec![0u8; padded];
                    ent[0..4].copy_from_slice(&next_off.to_le_bytes());
                    ent[8..16].copy_from_slice(&mt.to_le_bytes());
                    ent[24..32].copy_from_slice(&mt.to_le_bytes());
                    ent[32..40].copy_from_slice(&mt.to_le_bytes());
                    ent[40..48].copy_from_slice(&sz.to_le_bytes());
                    ent[56..60].copy_from_slice(&at.to_le_bytes());
                    ent[60..64].copy_from_slice(&(name_u16.len() as u32).to_le_bytes());
                    let fid_hash = {
                        use sha2::{Digest, Sha256};
                        let digest = Sha256::digest(name.as_bytes());
                        u64::from_le_bytes(digest[..8].try_into().unwrap())
                    };
                    ent[96..104].copy_from_slice(&fid_hash.to_le_bytes());
                    ent[104..104 + name_u16.len()].copy_from_slice(&name_u16);
                    items_buf.extend_from_slice(&ent);
                }
                if items_buf.is_empty() {
                    let mut r = make_resp_hdr(&req, STATUS_NO_MORE_FILES, session_id, tree_id);
                    r.resize(72, 0);
                    let _ = write_frame(&mut stream, r, sign_key, dialect);
                } else {
                    let mut r = make_resp_hdr(&req, STATUS_SUCCESS, session_id, tree_id);
                    r.extend_from_slice(&9u16.to_le_bytes());
                    r.extend_from_slice(&72u16.to_le_bytes());
                    r.extend_from_slice(&(items_buf.len() as u32).to_le_bytes());
                    r.extend_from_slice(&items_buf);
                    if !write_frame(&mut stream, r, sign_key, dialect) {
                        break;
                    }
                }
            }
            CMD_READ => {
                if !delay.is_zero() {
                    let deadline = std::time::Instant::now() + delay;
                    while !stop.load(Ordering::Acquire) && std::time::Instant::now() < deadline {
                        let remain = deadline.saturating_duration_since(std::time::Instant::now());
                        thread::sleep(remain.min(Duration::from_millis(50)));
                    }
                    if stop.load(Ordering::Acquire) {
                        break;
                    }
                }
                let len = u32::from_le_bytes(req[68..72].try_into().unwrap()) as usize;
                let off = u64::from_le_bytes(req[72..80].try_into().unwrap());
                let fid: [u8; 16] = req[80..96].try_into().unwrap();
                let Some((_, OpenObj::File(f))) = handles.get_mut(&fid) else {
                    let mut r = make_resp_hdr(&req, STATUS_ACCESS_DENIED, session_id, tree_id);
                    r.resize(72, 0);
                    let _ = write_frame(&mut stream, r, sign_key, dialect);
                    continue;
                };
                let _ = f.seek(SeekFrom::Start(off));
                let mut data = vec![0u8; len];
                let n = f.read(&mut data).unwrap_or(0);
                if n == 0 {
                    let mut r = make_resp_hdr(&req, STATUS_END_OF_FILE, session_id, tree_id);
                    r.resize(72, 0);
                    let _ = write_frame(&mut stream, r, sign_key, dialect);
                } else {
                    let mut r = make_resp_hdr(&req, STATUS_SUCCESS, session_id, tree_id);
                    r.extend_from_slice(&17u16.to_le_bytes());
                    r.push(80);
                    r.push(0);
                    r.extend_from_slice(&(n as u32).to_le_bytes());
                    r.extend_from_slice(&[0u8; 8]);
                    r.extend_from_slice(&data[..n]);
                    if !write_frame(&mut stream, r, sign_key, dialect) {
                        break;
                    }
                }
            }
            CMD_WRITE => {
                let data_off = u16::from_le_bytes(req[66..68].try_into().unwrap()) as usize;
                let len = u32::from_le_bytes(req[68..72].try_into().unwrap()) as usize;
                let off = u64::from_le_bytes(req[72..80].try_into().unwrap());
                let fid: [u8; 16] = req[80..96].try_into().unwrap();
                let Some((_, OpenObj::File(f))) = handles.get_mut(&fid) else {
                    let mut r = make_resp_hdr(&req, STATUS_ACCESS_DENIED, session_id, tree_id);
                    r.resize(72, 0);
                    let _ = write_frame(&mut stream, r, sign_key, dialect);
                    continue;
                };
                let _ = f.seek(SeekFrom::Start(off));
                let written = f.write(&req[data_off..data_off + len]).unwrap_or(0);
                let _ = f.flush();
                let mut r = make_resp_hdr(&req, STATUS_SUCCESS, session_id, tree_id);
                r.extend_from_slice(&17u16.to_le_bytes());
                r.extend_from_slice(&0u16.to_le_bytes());
                r.extend_from_slice(&(written as u32).to_le_bytes());
                r.extend_from_slice(&[0u8; 8]);
                if !write_frame(&mut stream, r, sign_key, dialect) {
                    break;
                }
            }
            CMD_SET_INFO => {
                let cls = req[67];
                let buf_len = u32::from_le_bytes(req[68..72].try_into().unwrap()) as usize;
                let buf_off = u16::from_le_bytes(req[72..74].try_into().unwrap()) as usize;
                let fid: [u8; 16] = req[80..96].try_into().unwrap();
                let buf = &req[buf_off..buf_off + buf_len];
                let path = handles.get(&fid).map(|(p, _)| p.clone());
                let status = if let Some(old_path) = path {
                    if cls == 0x0D && buf.first() == Some(&1) {
                        if old_path.is_dir() {
                            match fs::remove_dir(&old_path) {
                                Ok(_) => STATUS_SUCCESS,
                                Err(_) => STATUS_DIRECTORY_NOT_EMPTY,
                            }
                        } else {
                            // Close file handle before Windows unlink.
                            handles.remove(&fid);
                            match fs::remove_file(&old_path) {
                                Ok(_) => STATUS_SUCCESS,
                                Err(_) => STATUS_ACCESS_DENIED,
                            }
                        }
                    } else if cls == 0x0A && buf.len() >= 20 {
                        let replace = buf[0] != 0;
                        let name_len = u32::from_le_bytes(buf[16..20].try_into().unwrap()) as usize;
                        let new_rel = decode_utf16le(&buf[20..20 + name_len]);
                        if let Some(new_path) = safe_join(&root, &new_rel) {
                            if new_path.exists() && !replace {
                                STATUS_OBJECT_NAME_COLLISION
                            } else {
                                handles.remove(&fid);
                                if replace && new_path.exists() && new_path.is_file() {
                                    let _ = fs::remove_file(&new_path);
                                }
                                match fs::rename(&old_path, &new_path) {
                                    Ok(_) => STATUS_SUCCESS,
                                    Err(_) => STATUS_ACCESS_DENIED,
                                }
                            }
                        } else {
                            STATUS_OBJECT_NAME_NOT_FOUND
                        }
                    } else if cls == 0x14 && buf.len() >= 8 {
                        let eof = u64::from_le_bytes(buf[0..8].try_into().unwrap());
                        if let Some((_, OpenObj::File(file))) = handles.get(&fid) {
                            match file.set_len(eof) {
                                Ok(()) => STATUS_SUCCESS,
                                Err(_) => STATUS_ACCESS_DENIED,
                            }
                        } else {
                            STATUS_OBJECT_NAME_NOT_FOUND
                        }
                    } else if cls == 0x04 && buf.len() >= 40 {
                        let ft = u64::from_le_bytes(buf[16..24].try_into().unwrap());
                        let ms = filetime_to_unix_ms(ft);
                        if ms > 0 {
                            if let Some((_, OpenObj::File(file))) = handles.get(&fid) {
                                let target_time = UNIX_EPOCH + Duration::from_millis(ms as u64);
                                let _ = file.set_modified(target_time);
                            }
                        }
                        STATUS_SUCCESS
                    } else {
                        STATUS_ACCESS_DENIED
                    }
                } else {
                    STATUS_OBJECT_NAME_NOT_FOUND
                };
                let mut r = make_resp_hdr(&req, status, session_id, tree_id);
                r.resize(66, 0);
                let _ = write_frame(&mut stream, r, sign_key, dialect);
            }
            CMD_CLOSE => {
                let fid: [u8; 16] = req[72..88].try_into().unwrap();
                handles.remove(&fid);
                dir_listed.remove(&fid);
                let mut r = make_resp_hdr(&req, STATUS_SUCCESS, session_id, tree_id);
                r.resize(124, 0);
                r[64..66].copy_from_slice(&60u16.to_le_bytes());
                let _ = write_frame(&mut stream, r, sign_key, dialect);
            }
            CMD_TREE_DISCONNECT | CMD_LOGOFF => {
                let mut r = make_resp_hdr(&req, STATUS_SUCCESS, session_id, tree_id);
                r.resize(68, 0);
                let _ = write_frame(&mut stream, r, sign_key, dialect);
                if cmd == CMD_LOGOFF {
                    break;
                }
            }
            _ => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SmbClient, SmbConfig, SmbError};

    #[test]
    fn roundtrip_smb2_operations_on_custom_port() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("hello.txt"), b"hello smb2").unwrap();
        fs::write(dir.path().join("forbidden.txt"), b"secret").unwrap();
        fs::create_dir(dir.path().join("sub")).unwrap();
        fs::write(dir.path().join("sub/nested.txt"), b"nested").unwrap();

        let srv = MockSmbServer::start(
            dir.path().to_path_buf(),
            MockSmbPolicy {
                share: "nas".into(),
                username: "alice".into(),
                password: "pw".into(),
                allow_anonymous: true,
                denied_names: vec!["forbidden.txt".into()],
                require_signing: true,
            },
        )
        .unwrap();

        // Wrong share & wrong password diagnostics
        let bad_share = SmbClient::connect(&SmbConfig {
            host: "127.0.0.1".into(),
            port: srv.port,
            share: "wrong".into(),
            username: "alice".into(),
            password: "pw".into(),
            ..Default::default()
        });
        assert!(matches!(bad_share, Err(SmbError::BadShare(_))));

        let bad_pw = SmbClient::connect(&SmbConfig {
            host: "127.0.0.1".into(),
            port: srv.port,
            share: "nas".into(),
            username: "alice".into(),
            password: "bad".into(),
            ..Default::default()
        });
        assert!(matches!(bad_pw, Err(SmbError::AuthFailed(_))));

        // Authenticated session
        let mut client = SmbClient::connect(&SmbConfig {
            host: "127.0.0.1".into(),
            port: srv.port,
            share: "nas".into(),
            username: "alice".into(),
            password: "pw".into(),
            ..Default::default()
        })
        .unwrap();

        let list = client.list_directory("").unwrap();
        assert!(list.iter().any(|e| e.name == "sub" && e.is_dir));
        assert!(list.iter().any(|e| e.name == "hello.txt" && !e.is_dir));

        let (bytes, sz) = client.read_range("hello.txt", 0, 1024).unwrap();
        assert_eq!(sz, 10);
        assert_eq!(bytes, b"hello smb2");

        assert!(matches!(
            client.read_range("forbidden.txt", 0, 100),
            Err(SmbError::AccessDenied(_))
        ));

        // Mkdir & collision
        client.create_directory("created").unwrap();
        assert!(matches!(
            client.create_directory("created"),
            Err(SmbError::AlreadyExists(_))
        ));

        // Write & rename collision
        let wf = client.open_write("created/up.bin", true).unwrap();
        let payload = vec![0x5Au8; 150_000];
        let mut off = 0usize;
        while off < payload.len() {
            let n = client.write_at(wf, off as u64, &payload[off..]).unwrap() as usize;
            off += n;
        }
        client.close_file(wf).unwrap();
        let (down, down_sz) = client.read_range("created/up.bin", 0, 200_000).unwrap();
        assert_eq!(down_sz, 150_000);
        assert_eq!(down, payload);

        // Collision on rename must not overwrite hello.txt
        assert!(matches!(
            client.rename("created/up.bin", "hello.txt"),
            Err(SmbError::AlreadyExists(_))
        ));
        client
            .rename("created/up.bin", "created/renamed.bin")
            .unwrap();

        // Non-empty dir cannot delete, empty can
        assert!(matches!(
            client.delete_item("created", true),
            Err(SmbError::DirectoryNotEmpty(_))
        ));
        client.delete_item("created/renamed.bin", false).unwrap();
        client.delete_item("created", true).unwrap();

        // Anonymous session
        let mut anon = SmbClient::connect(&SmbConfig {
            host: "127.0.0.1".into(),
            port: srv.port,
            share: "nas".into(),
            ..Default::default()
        })
        .unwrap();
        assert!(!anon.list_directory("sub").unwrap().is_empty());

        // Atomic rename_replace, ensure_directory_all, change_time_ms/file_id, set_mtime, delete_if_exists
        client.ensure_directory_all("deep/a/b").unwrap();
        client.ensure_directory_all("deep/a/b").unwrap();
        let f1 = client.open_write("deep/a/b/tmp.part", true).unwrap();
        client.write_at(f1, 0, b"v1").unwrap();
        client.close_file(f1).unwrap();
        client
            .rename_replace("deep/a/b/tmp.part", "deep/a/b/final.txt", true)
            .unwrap();
        let f2 = client.open_write("deep/a/b/tmp2.part", true).unwrap();
        client.write_at(f2, 0, b"v2-updated").unwrap();
        client.close_file(f2).unwrap();
        client
            .rename_replace("deep/a/b/tmp2.part", "deep/a/b/final.txt", true)
            .unwrap();
        let (final_bytes, _) = client.read_range("deep/a/b/final.txt", 0, 100).unwrap();
        assert_eq!(final_bytes, b"v2-updated");
        let target_ms = 1_700_000_000_000i64;
        client.set_mtime("deep/a/b/final.txt", target_ms).unwrap();
        let entries = client.list_directory("deep/a/b").unwrap();
        let ent = entries.iter().find(|e| e.name == "final.txt").unwrap();
        assert!(ent.file_id != 0);
        assert!(ent.change_time_ms > 0);
        assert!((ent.mtime_ms - target_ms).abs() < 2000);
        let st = client.stat("deep/a/b/final.txt").unwrap();
        assert!(st.change_time_ms > 0);
        client.delete_if_exists("deep/a/b/nonexistent.txt").unwrap();
        client.delete_if_exists("deep/a/b/final.txt").unwrap();
        client.delete_if_exists("deep/a/b/final.txt").unwrap();
    }

    #[test]
    fn broken_socket_short_circuits_without_blocking() {
        let dir = tempfile::tempdir().unwrap();
        let srv = MockSmbServer::start(
            dir.path().to_path_buf(),
            MockSmbPolicy {
                share: "nas".into(),
                allow_anonymous: true,
                ..Default::default()
            },
        )
        .unwrap();
        let mut client = SmbClient::connect(&SmbConfig {
            host: "127.0.0.1".into(),
            port: srv.port,
            share: "nas".into(),
            ..Default::default()
        })
        .unwrap();
        drop(srv);
        assert!(matches!(
            client.list_directory(""),
            Err(SmbError::Network(_))
        ));
        assert!(client.is_broken());
        let t0 = std::time::Instant::now();
        assert!(matches!(
            client.stat("missing.txt"),
            Err(SmbError::Network(_))
        ));
        assert!(t0.elapsed() < Duration::from_millis(200));
    }

    #[test]
    fn abort_handle_unblocks_stalled_read() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("slow.bin"), vec![1u8; 64]).unwrap();
        let srv = MockSmbServer::start_with_read_delay(
            dir.path().to_path_buf(),
            MockSmbPolicy {
                share: "nas".into(),
                allow_anonymous: true,
                ..Default::default()
            },
            Duration::from_secs(10),
        )
        .unwrap();
        let mut client = SmbClient::connect(&SmbConfig {
            host: "127.0.0.1".into(),
            port: srv.port,
            share: "nas".into(),
            ..Default::default()
        })
        .unwrap();
        let abort = client.abort_handle().unwrap();
        let killer = thread::spawn(move || {
            thread::sleep(Duration::from_millis(150));
            abort.abort();
        });
        let t0 = std::time::Instant::now();
        let res = client.read_range("slow.bin", 0, 64);
        let elapsed = t0.elapsed();
        killer.join().unwrap();
        assert!(matches!(res, Err(SmbError::Network(_))));
        assert!(client.is_broken());
        assert!(
            elapsed < Duration::from_secs(2),
            "abort took too long: {elapsed:?}"
        );
    }

    #[test]
    fn transact_skips_netbios_keepalive_and_unsolicited_notification() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
            let req = match read_frame(&mut stream) {
                FrameOutcome::Frame(f) => f,
                _ => return,
            };
            // Send NetBIOS Session Keep-Alive [0x85, 0, 0, 0].
            let _ = stream.write_all(&[0x85, 0, 0, 0]);
            // Send unsolicited SMB2 notification with MessageId = u64::MAX.
            let mut notif = vec![0u8; 64];
            notif[0..4].copy_from_slice(&SMB2_MAGIC);
            notif[4..6].copy_from_slice(&64u16.to_le_bytes());
            notif[16..20].copy_from_slice(&FLAG_SERVER_TO_REDIR.to_le_bytes());
            notif[24..32].copy_from_slice(&u64::MAX.to_le_bytes());
            let _ = write_frame(&mut stream, notif, None, DIALECT_SMB2_1);
            // Send real NEGOTIATE error so connect() terminates deterministically after parsing it.
            let mut r = make_resp_hdr(&req, STATUS_ACCESS_DENIED, 0, 0);
            r.resize(128, 0);
            let _ = write_frame(&mut stream, r, None, DIALECT_SMB2_1);
        });
        let res = SmbClient::connect(&SmbConfig {
            host: "127.0.0.1".into(),
            port,
            share: "nas".into(),
            ..Default::default()
        });
        server.join().unwrap();
        assert!(matches!(res, Err(SmbError::AccessDenied(_))));
    }

    #[test]
    fn pipelined_large_mtu_write_and_read_stream_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let srv = MockSmbServer::start(
            dir.path().to_path_buf(),
            MockSmbPolicy {
                share: "nas".into(),
                allow_anonymous: true,
                ..Default::default()
            },
        )
        .unwrap();
        let mut client = SmbClient::connect(&SmbConfig {
            host: "127.0.0.1".into(),
            port: srv.port,
            share: "nas".into(),
            ..Default::default()
        })
        .unwrap();
        assert!(
            client.max_write_size > 65536,
            "expected LARGE_MTU max_write_size > 65536, got {}",
            client.max_write_size
        );
        assert!(
            client.credits_available() > 1,
            "expected accumulated credits > 1, got {}",
            client.credits_available()
        );

        let total = 1536 * 1024usize;
        let payload: Vec<u8> = (0..total).map(|i| ((i * 31 + 17) & 0xFF) as u8).collect();
        let wf = client.open_write("big.bin", true).unwrap();
        let mut src_pos = 0usize;
        let mut last_acked = 0u64;
        let written = client
            .write_stream::<SmbError>(
                wf,
                256 * 1024,
                512 * 1024,
                |buf| {
                    let rem = payload.len() - src_pos;
                    let n = rem.min(buf.len());
                    if n > 0 {
                        buf[..n].copy_from_slice(&payload[src_pos..src_pos + n]);
                        src_pos += n;
                    }
                    Ok(n)
                },
                |acked| {
                    assert!(acked >= last_acked);
                    last_acked = acked;
                    Ok(())
                },
                |e, _| e,
            )
            .unwrap();
        client.close_file(wf).unwrap();
        assert_eq!(written, total as u64);
        assert_eq!(last_acked, total as u64);

        let (rf, sz) = client.open_read("big.bin").unwrap();
        assert_eq!(sz, total as u64);
        let mut got = Vec::with_capacity(total);
        let read_total = client
            .read_stream::<SmbError>(
                rf,
                sz,
                256 * 1024,
                512 * 1024,
                |chunk, _| {
                    got.extend_from_slice(chunk);
                    Ok(())
                },
                |e, _| e,
            )
            .unwrap();
        client.close_file(rf).unwrap();
        assert_eq!(read_total, total as u64);
        assert_eq!(got, payload);
    }

    #[test]
    fn pipelined_write_stream_handles_out_of_order_responses() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
            // Negotiate
            let req = match read_frame(&mut stream) {
                FrameOutcome::Frame(f) => f,
                _ => return,
            };
            let mut r = make_resp_hdr(&req, STATUS_SUCCESS, 0, 0);
            r.resize(128, 0);
            r[64..66].copy_from_slice(&65u16.to_le_bytes());
            r[66..68].copy_from_slice(&1u16.to_le_bytes());
            r[68..70].copy_from_slice(&DIALECT_SMB2_1.to_le_bytes());
            r[88..92].copy_from_slice(&CAP_LARGE_MTU.to_le_bytes());
            r[92..96].copy_from_slice(&262_144u32.to_le_bytes());
            r[96..100].copy_from_slice(&262_144u32.to_le_bytes());
            r[100..104].copy_from_slice(&262_144u32.to_le_bytes());
            let _ = write_frame(&mut stream, r, None, DIALECT_SMB2_1);

            // Session setup (accept immediately)
            let req = match read_frame(&mut stream) {
                FrameOutcome::Frame(f) => f,
                _ => return,
            };
            let mut r = make_resp_hdr(&req, STATUS_SUCCESS, 0x2001, 0);
            r.extend_from_slice(&9u16.to_le_bytes());
            r.extend_from_slice(&[0u8; 6]);
            let _ = write_frame(&mut stream, r, None, DIALECT_SMB2_1);

            // Tree connect
            let req = match read_frame(&mut stream) {
                FrameOutcome::Frame(f) => f,
                _ => return,
            };
            let mut r = make_resp_hdr(&req, STATUS_SUCCESS, 0x2001, 7);
            r.extend_from_slice(&16u16.to_le_bytes());
            r.extend_from_slice(&[1, 0, 0, 0]);
            r.extend_from_slice(&0u64.to_le_bytes());
            r.extend_from_slice(&0x001F_01FFu32.to_le_bytes());
            let _ = write_frame(&mut stream, r, None, DIALECT_SMB2_1);

            // Create
            let req = match read_frame(&mut stream) {
                FrameOutcome::Frame(f) => f,
                _ => return,
            };
            let mut r = make_resp_hdr(&req, STATUS_SUCCESS, 0x2001, 7);
            r.resize(144, 0);
            r[64..66].copy_from_slice(&89u16.to_le_bytes());
            r[128..144].copy_from_slice(&[1u8; 16]);
            let _ = write_frame(&mut stream, r, None, DIALECT_SMB2_1);

            // Expect 2 pipelined writes and reply to the 2nd BEFORE the 1st.
            let w1 = match read_frame(&mut stream) {
                FrameOutcome::Frame(f) => f,
                _ => return,
            };
            let w2 = match read_frame(&mut stream) {
                FrameOutcome::Frame(f) => f,
                _ => return,
            };
            for w in [w2, w1] {
                let len = u32::from_le_bytes(w[68..72].try_into().unwrap());
                let mut r = make_resp_hdr(&w, STATUS_SUCCESS, 0x2001, 7);
                r.extend_from_slice(&17u16.to_le_bytes());
                r.extend_from_slice(&0u16.to_le_bytes());
                r.extend_from_slice(&len.to_le_bytes());
                r.extend_from_slice(&[0u8; 8]);
                let _ = write_frame(&mut stream, r, None, DIALECT_SMB2_1);
            }

            // Handle any ramped-up follow-up writes until Close.
            while let FrameOutcome::Frame(req) = read_frame(&mut stream) {
                let cmd = u16::from_le_bytes(req[12..14].try_into().unwrap());
                if cmd == CMD_WRITE {
                    let len = u32::from_le_bytes(req[68..72].try_into().unwrap());
                    let mut r = make_resp_hdr(&req, STATUS_SUCCESS, 0x2001, 7);
                    r.extend_from_slice(&17u16.to_le_bytes());
                    r.extend_from_slice(&0u16.to_le_bytes());
                    r.extend_from_slice(&len.to_le_bytes());
                    r.extend_from_slice(&[0u8; 8]);
                    let _ = write_frame(&mut stream, r, None, DIALECT_SMB2_1);
                } else {
                    let mut r = make_resp_hdr(&req, STATUS_SUCCESS, 0x2001, 7);
                    r.resize(124, 0);
                    r[64..66].copy_from_slice(&60u16.to_le_bytes());
                    let _ = write_frame(&mut stream, r, None, DIALECT_SMB2_1);
                    break;
                }
            }
        });

        let mut client = SmbClient::connect(&SmbConfig {
            host: "127.0.0.1".into(),
            port,
            share: "nas".into(),
            ..Default::default()
        })
        .unwrap();
        let fid = client.open_write("ooo.bin", true).unwrap();
        let total = 512 * 1024usize;
        let data = vec![0x42u8; total];
        let mut pos = 0usize;
        let written = client
            .write_stream::<SmbError>(
                fid,
                256 * 1024,
                512 * 1024,
                |buf| {
                    let n = (data.len() - pos).min(buf.len());
                    if n > 0 {
                        buf[..n].copy_from_slice(&data[pos..pos + n]);
                        pos += n;
                    }
                    Ok(n)
                },
                |_| Ok(()),
                |e, _| e,
            )
            .unwrap();
        client.close_file(fid).unwrap();
        server.join().unwrap();
        assert_eq!(written, total as u64);
    }

    #[test]
    fn full_duplex_1mib_write_stream_and_eof_prealloc_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let srv = MockSmbServer::start(
            dir.path().to_path_buf(),
            MockSmbPolicy {
                share: "nas".into(),
                allow_anonymous: true,
                ..Default::default()
            },
        )
        .unwrap();
        let mut client = SmbClient::connect(&SmbConfig {
            host: "127.0.0.1".into(),
            port: srv.port,
            share: "nas".into(),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(client.max_write_size, 1_048_576);
        assert!(
            client.credits_available() >= 128,
            "expected credits >= 128, got {}",
            client.credits_available()
        );

        let total = 3 * 1024 * 1024 + 512 * 1024;
        for (name, seed) in [("big1.bin", 17u8), ("big2.bin", 53u8)] {
            let payload: Vec<u8> = (0..total)
                .map(|i: usize| ((i.wrapping_mul(31) + seed as usize) & 0xFF) as u8)
                .collect();
            let wf = client.open_write(name, true).unwrap();
            client.set_end_of_file(wf, total as u64).unwrap();
            let mut src_pos = 0usize;
            let written = client
                .write_stream::<SmbError>(
                    wf,
                    1024 * 1024,
                    8 * 1024 * 1024,
                    |buf| {
                        let rem = payload.len() - src_pos;
                        let n = rem.min(buf.len());
                        if n > 0 {
                            buf[..n].copy_from_slice(&payload[src_pos..src_pos + n]);
                            src_pos += n;
                        }
                        Ok(n)
                    },
                    |_| Ok(()),
                    |e, _| e,
                )
                .unwrap();
            client.close_file(wf).unwrap();
            assert_eq!(written, total as u64);

            let (rf, sz) = client.open_read(name).unwrap();
            assert_eq!(sz, total as u64);
            let mut got = Vec::with_capacity(total);
            let read_total = client
                .read_stream::<SmbError>(
                    rf,
                    sz,
                    1024 * 1024,
                    4 * 1024 * 1024,
                    |chunk, _| {
                        got.extend_from_slice(chunk);
                        Ok(())
                    },
                    |e, _| e,
                )
                .unwrap();
            client.close_file(rf).unwrap();
            assert_eq!(read_total, total as u64);
            assert_eq!(got, payload);
        }
    }

    #[test]
    fn full_duplex_write_stream_abort_unblocks_promptly() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_srv = stop.clone();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
            // Negotiate
            let req = match read_frame(&mut stream) {
                FrameOutcome::Frame(f) => f,
                _ => return,
            };
            let mut r = make_resp_hdr(&req, STATUS_SUCCESS, 0, 0);
            r.resize(128, 0);
            r[64..66].copy_from_slice(&65u16.to_le_bytes());
            r[66..68].copy_from_slice(&1u16.to_le_bytes());
            r[68..70].copy_from_slice(&DIALECT_SMB2_1.to_le_bytes());
            r[88..92].copy_from_slice(&CAP_LARGE_MTU.to_le_bytes());
            r[92..96].copy_from_slice(&1_048_576u32.to_le_bytes());
            r[96..100].copy_from_slice(&1_048_576u32.to_le_bytes());
            r[100..104].copy_from_slice(&1_048_576u32.to_le_bytes());
            let _ = write_frame(&mut stream, r, None, DIALECT_SMB2_1);

            // Session setup
            let req = match read_frame(&mut stream) {
                FrameOutcome::Frame(f) => f,
                _ => return,
            };
            let mut r = make_resp_hdr(&req, STATUS_SUCCESS, 0x3001, 0);
            r.extend_from_slice(&9u16.to_le_bytes());
            r.extend_from_slice(&[0u8; 6]);
            let _ = write_frame(&mut stream, r, None, DIALECT_SMB2_1);

            // Tree connect
            let req = match read_frame(&mut stream) {
                FrameOutcome::Frame(f) => f,
                _ => return,
            };
            let mut r = make_resp_hdr(&req, STATUS_SUCCESS, 0x3001, 9);
            r.extend_from_slice(&16u16.to_le_bytes());
            r.extend_from_slice(&[1, 0, 0, 0]);
            r.extend_from_slice(&0u64.to_le_bytes());
            r.extend_from_slice(&0x001F_01FFu32.to_le_bytes());
            let _ = write_frame(&mut stream, r, None, DIALECT_SMB2_1);

            // Create
            let req = match read_frame(&mut stream) {
                FrameOutcome::Frame(f) => f,
                _ => return,
            };
            let mut r = make_resp_hdr(&req, STATUS_SUCCESS, 0x3001, 9);
            r.resize(144, 0);
            r[64..66].copy_from_slice(&89u16.to_le_bytes());
            r[128..144].copy_from_slice(&[2u8; 16]);
            let _ = write_frame(&mut stream, r, None, DIALECT_SMB2_1);

            // Read the first write frame, then stall without replying.
            let _ = read_frame(&mut stream);
            while !stop_srv.load(Ordering::Acquire) {
                thread::sleep(Duration::from_millis(25));
            }
        });

        let mut client = SmbClient::connect(&SmbConfig {
            host: "127.0.0.1".into(),
            port,
            share: "nas".into(),
            ..Default::default()
        })
        .unwrap();
        let fid = client.open_write("stall.bin", true).unwrap();
        let abort = client.abort_handle().unwrap();
        let killer = thread::spawn(move || {
            thread::sleep(Duration::from_millis(150));
            abort.abort();
        });
        let payload = vec![0x77u8; 2 * 1024 * 1024];
        let mut pos = 0usize;
        let t0 = std::time::Instant::now();
        let res = client.write_stream::<SmbError>(
            fid,
            1024 * 1024,
            8 * 1024 * 1024,
            |buf| {
                let n = (payload.len() - pos).min(buf.len());
                if n > 0 {
                    buf[..n].copy_from_slice(&payload[pos..pos + n]);
                    pos += n;
                }
                Ok(n)
            },
            |_| Ok(()),
            |e, _| e,
        );
        let elapsed = t0.elapsed();
        killer.join().unwrap();
        stop.store(true, Ordering::Release);
        server.join().unwrap();
        assert!(matches!(res, Err(SmbError::Network(_))));
        assert!(client.is_broken());
        assert!(
            elapsed < Duration::from_secs(2),
            "full-duplex abort took too long: {elapsed:?}"
        );
    }

    #[test]
    fn smb311_preauth_signed_tree_connect_and_write_stream_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        // 1. Optional signing: TREE_CONNECT must still be signed per MS-SMB2 3.2.4.2.4, data unsigned.
        let srv_opt = MockSmbServer::start_with_dialect(
            dir.path().to_path_buf(),
            MockSmbPolicy {
                share: "nas".into(),
                username: "alice".into(),
                password: "pw".into(),
                allow_anonymous: true,
                denied_names: vec![],
                require_signing: false,
            },
            DIALECT_SMB3_1_1,
        )
        .unwrap();
        let mut client = SmbClient::connect(&SmbConfig {
            host: "127.0.0.1".into(),
            port: srv_opt.port,
            share: "nas".into(),
            username: "alice".into(),
            password: "pw".into(),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(client.dialect_label(), "SMB 3.1.1");
        assert_eq!(client.max_write_size, 1_048_576);
        assert!(client.session_diagnostics().contains("signed=false"));

        let total = 3 * 1024 * 1024 + 512 * 1024;
        let payload: Vec<u8> = (0..total)
            .map(|i: usize| ((i.wrapping_mul(19) + 7) & 0xFF) as u8)
            .collect();
        let wf = client.open_write("smb311.bin", true).unwrap();
        client.set_end_of_file(wf, total as u64).unwrap();
        let mut pos = 0usize;
        let written = client
            .write_stream::<SmbError>(
                wf,
                1024 * 1024,
                8 * 1024 * 1024,
                |buf| {
                    let n = (payload.len() - pos).min(buf.len());
                    if n > 0 {
                        buf[..n].copy_from_slice(&payload[pos..pos + n]);
                        pos += n;
                    }
                    Ok(n)
                },
                |_| Ok(()),
                |e, _| e,
            )
            .unwrap();
        client.close_file(wf).unwrap();
        assert_eq!(written, total as u64);

        let (rf, sz) = client.open_read("smb311.bin").unwrap();
        assert_eq!(sz, total as u64);
        let mut got = Vec::with_capacity(total);
        client
            .read_stream::<SmbError>(
                rf,
                sz,
                1024 * 1024,
                4 * 1024 * 1024,
                |chunk, _| {
                    got.extend_from_slice(chunk);
                    Ok(())
                },
                |e, _| e,
            )
            .unwrap();
        client.close_file(rf).unwrap();
        assert_eq!(got, payload);

        // Anonymous SMB 3.1.1 guest session leaves TREE_CONNECT unsigned.
        let mut anon = SmbClient::connect(&SmbConfig {
            host: "127.0.0.1".into(),
            port: srv_opt.port,
            share: "nas".into(),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(anon.dialect_label(), "SMB 3.1.1");
        assert!(anon
            .list_directory("")
            .unwrap()
            .iter()
            .any(|e| e.name == "smb311.bin"));
        drop(anon);
        drop(client);
        drop(srv_opt);

        // 2. Mandatory signing: every SMB 3.1.1 request is signed & verified with AES-128-CMAC.
        let srv_req = MockSmbServer::start_with_dialect(
            dir.path().to_path_buf(),
            MockSmbPolicy {
                share: "nas".into(),
                username: "alice".into(),
                password: "pw".into(),
                allow_anonymous: false,
                denied_names: vec![],
                require_signing: true,
            },
            DIALECT_SMB3_1_1,
        )
        .unwrap();
        let mut signed = SmbClient::connect(&SmbConfig {
            host: "127.0.0.1".into(),
            port: srv_req.port,
            share: "nas".into(),
            username: "alice".into(),
            password: "pw".into(),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(signed.dialect_label(), "SMB 3.1.1");
        assert!(signed.session_diagnostics().contains("signed=true"));
        let sample = vec![0x9Au8; 512 * 1024];
        let wf = signed.open_write("smb311_signed.bin", true).unwrap();
        let mut spos = 0usize;
        let sw = signed
            .write_stream::<SmbError>(
                wf,
                256 * 1024,
                512 * 1024,
                |buf| {
                    let n = (sample.len() - spos).min(buf.len());
                    if n > 0 {
                        buf[..n].copy_from_slice(&sample[spos..spos + n]);
                        spos += n;
                    }
                    Ok(n)
                },
                |_| Ok(()),
                |e, _| e,
            )
            .unwrap();
        signed.close_file(wf).unwrap();
        assert_eq!(sw, sample.len() as u64);
        assert!(signed
            .list_directory("")
            .unwrap()
            .iter()
            .any(|e| e.name == "smb311_signed.bin"));
    }
}
