use crate::md4::md4;
use anyhow::{ensure, Result};
use hmac::{Hmac, Mac};
use md5::Md5;
use rand::RngCore;
use std::time::{SystemTime, UNIX_EPOCH};

type HmacMd5 = Hmac<Md5>;

const SIGNATURE: &[u8; 8] = b"NTLMSSP\0";

pub const NTLMSSP_NEGOTIATE_UNICODE: u32 = 0x0000_0001;
pub const NTLMSSP_NEGOTIATE_OEM: u32 = 0x0000_0002;
pub const NTLMSSP_REQUEST_TARGET: u32 = 0x0000_0004;
pub const NTLMSSP_NEGOTIATE_NTLM: u32 = 0x0000_0200;
pub const NTLMSSP_NEGOTIATE_ALWAYS_SIGN: u32 = 0x0000_8000;
pub const NTLMSSP_NEGOTIATE_EXTENDED_SESSIONSECURITY: u32 = 0x0008_0000;
pub const NTLMSSP_NEGOTIATE_TARGET_INFO: u32 = 0x0080_0000;
pub const NTLMSSP_NEGOTIATE_128: u32 = 0x2000_0000;
pub const NTLMSSP_NEGOTIATE_56: u32 = 0x8000_0000;

pub fn utf16le(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() * 2);
    for u in s.encode_utf16() {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

pub fn decode_utf16le(bytes: &[u8]) -> String {
    let u16s: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    String::from_utf16_lossy(&u16s)
}

fn hmac_md5(key: &[u8], data: &[u8]) -> [u8; 16] {
    let mut mac = <HmacMd5 as Mac>::new_from_slice(key).expect("HMAC key");
    mac.update(data);
    mac.finalize().into_bytes().into()
}

pub fn create_type1_message(domain: &str, workstation: &str) -> Vec<u8> {
    let flags = NTLMSSP_NEGOTIATE_UNICODE
        | NTLMSSP_NEGOTIATE_OEM
        | NTLMSSP_REQUEST_TARGET
        | NTLMSSP_NEGOTIATE_NTLM
        | NTLMSSP_NEGOTIATE_ALWAYS_SIGN
        | NTLMSSP_NEGOTIATE_EXTENDED_SESSIONSECURITY
        | NTLMSSP_NEGOTIATE_TARGET_INFO
        | NTLMSSP_NEGOTIATE_128
        | NTLMSSP_NEGOTIATE_56;

    let dom = domain.as_bytes();
    let ws = workstation.as_bytes();
    let mut buf = Vec::with_capacity(32 + dom.len() + ws.len());
    buf.extend_from_slice(SIGNATURE);
    buf.extend_from_slice(&1u32.to_le_bytes());
    buf.extend_from_slice(&flags.to_le_bytes());

    let domain_offset = 32u32;
    let ws_offset = domain_offset + dom.len() as u32;
    buf.extend_from_slice(&(dom.len() as u16).to_le_bytes());
    buf.extend_from_slice(&(dom.len() as u16).to_le_bytes());
    buf.extend_from_slice(&domain_offset.to_le_bytes());

    buf.extend_from_slice(&(ws.len() as u16).to_le_bytes());
    buf.extend_from_slice(&(ws.len() as u16).to_le_bytes());
    buf.extend_from_slice(&ws_offset.to_le_bytes());

    buf.extend_from_slice(dom);
    buf.extend_from_slice(ws);
    buf
}

#[derive(Debug, Clone)]
pub struct Type2Challenge {
    pub flags: u32,
    pub challenge: [u8; 8],
    pub target_name: String,
    pub target_info: Vec<u8>,
}

pub fn decode_type2_message(buf: &[u8]) -> Result<Type2Challenge> {
    ensure!(buf.len() >= 32, "NTLMv2 Type 2 报文过短");
    ensure!(&buf[0..8] == SIGNATURE, "无效的 NTLMSSP 签名");
    let msg_type = u32::from_le_bytes(buf[8..12].try_into()?);
    ensure!(msg_type == 2, "预期 NTLM Type 2 质询，收到 {msg_type}");

    let target_len = u16::from_le_bytes(buf[12..14].try_into()?) as usize;
    let target_offset = u32::from_le_bytes(buf[16..20].try_into()?) as usize;
    let flags = u32::from_le_bytes(buf[20..24].try_into()?);
    let challenge: [u8; 8] = buf[24..32].try_into()?;

    let target_name = if target_len > 0 && target_offset + target_len <= buf.len() {
        let slice = &buf[target_offset..target_offset + target_len];
        if flags & NTLMSSP_NEGOTIATE_UNICODE != 0 {
            decode_utf16le(slice)
        } else {
            String::from_utf8_lossy(slice).into_owned()
        }
    } else {
        String::new()
    };

    let mut target_info = Vec::new();
    if flags & NTLMSSP_NEGOTIATE_TARGET_INFO != 0 && buf.len() >= 48 {
        let info_len = u16::from_le_bytes(buf[40..42].try_into()?) as usize;
        let info_offset = u32::from_le_bytes(buf[44..48].try_into()?) as usize;
        if info_len > 0 && info_offset + info_len <= buf.len() {
            target_info = buf[info_offset..info_offset + info_len].to_vec();
        }
    }

    Ok(Type2Challenge {
        flags,
        challenge,
        target_name,
        target_info,
    })
}

pub fn create_type3_message(
    type2: &Type2Challenge,
    username: &str,
    password: &str,
    domain: &str,
    workstation: &str,
) -> (Vec<u8>, [u8; 16], bool) {
    let mut nonce = [0u8; 8];
    rand::rngs::OsRng.fill_bytes(&mut nonce);
    let now_unix_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    create_type3_with_nonce(
        type2,
        username,
        password,
        domain,
        workstation,
        nonce,
        now_unix_ms,
    )
}

pub fn create_type3_with_nonce(
    type2: &Type2Challenge,
    username: &str,
    password: &str,
    domain: &str,
    workstation: &str,
    client_nonce: [u8; 8],
    unix_ms: u64,
) -> (Vec<u8>, [u8; 16], bool) {
    let anonymous = username.trim().is_empty() && password.is_empty();
    // The account's domain must match DomainName in the authenticate message.
    // A NAS challenge's TargetName identifies the server, not the user's domain.
    let domain_target = domain.trim();

    let (lm_resp, nt_resp, session_key) = if anonymous {
        (vec![0u8], Vec::new(), [0u8; 16])
    } else {
        let ntlm_hash = md4(&utf16le(password));
        let identity = utf16le(&format!("{}{}", username.to_uppercase(), domain_target));
        let ntlmv2_hash = hmac_md5(&ntlm_hash, &identity);

        let mut lm_input = Vec::with_capacity(16);
        lm_input.extend_from_slice(&type2.challenge);
        lm_input.extend_from_slice(&client_nonce);
        let lm_proof = hmac_md5(&ntlmv2_hash, &lm_input);
        let mut lm_resp = Vec::with_capacity(24);
        lm_resp.extend_from_slice(&lm_proof);
        lm_resp.extend_from_slice(&client_nonce);

        let filetime = (unix_ms + 11_644_473_600_000) * 10_000;
        let mut blob = Vec::with_capacity(28 + type2.target_info.len() + 4);
        blob.extend_from_slice(&0x0000_0101u32.to_le_bytes()); // RespType=1, HiRespType=1
        blob.extend_from_slice(&0u32.to_le_bytes()); // Reserved
        blob.extend_from_slice(&filetime.to_le_bytes());
        blob.extend_from_slice(&client_nonce);
        blob.extend_from_slice(&0u32.to_le_bytes()); // Reserved
        blob.extend_from_slice(&type2.target_info);
        blob.extend_from_slice(&0u32.to_le_bytes()); // Reserved end

        let mut nt_input = Vec::with_capacity(8 + blob.len());
        nt_input.extend_from_slice(&type2.challenge);
        nt_input.extend_from_slice(&blob);
        let nt_proof = hmac_md5(&ntlmv2_hash, &nt_input);
        let mut nt_resp = Vec::with_capacity(16 + blob.len());
        nt_resp.extend_from_slice(&nt_proof);
        nt_resp.extend_from_slice(&blob);

        let session_key = hmac_md5(&ntlmv2_hash, &nt_proof);
        (lm_resp, nt_resp, session_key)
    };

    let dom_buf = if anonymous {
        Vec::new()
    } else {
        utf16le(domain_target)
    };
    let user_buf = if anonymous {
        Vec::new()
    } else {
        utf16le(username)
    };
    let ws_buf = utf16le(workstation);

    let header_len = 64usize;
    let lm_off = header_len;
    let nt_off = lm_off + lm_resp.len();
    let dom_off = nt_off + nt_resp.len();
    let user_off = dom_off + dom_buf.len();
    let ws_off = user_off + user_buf.len();
    let sess_off = ws_off + ws_buf.len();

    let mut out = Vec::with_capacity(sess_off);
    out.extend_from_slice(SIGNATURE);
    out.extend_from_slice(&3u32.to_le_bytes());

    let push_sec = |out: &mut Vec<u8>, len: usize, off: usize| {
        out.extend_from_slice(&(len as u16).to_le_bytes());
        out.extend_from_slice(&(len as u16).to_le_bytes());
        out.extend_from_slice(&(off as u32).to_le_bytes());
    };

    push_sec(&mut out, lm_resp.len(), lm_off);
    push_sec(&mut out, nt_resp.len(), nt_off);
    push_sec(&mut out, dom_buf.len(), dom_off);
    push_sec(&mut out, user_buf.len(), user_off);
    push_sec(&mut out, ws_buf.len(), ws_off);
    push_sec(&mut out, 0, sess_off);
    // Never echo KEY_EXCH or SEAL since Type 1 did not request them and no encrypted session key is sent.
    let type3_flags = type2.flags & !0x4000_0020;
    out.extend_from_slice(&type3_flags.to_le_bytes());

    out.extend_from_slice(&lm_resp);
    out.extend_from_slice(&nt_resp);
    out.extend_from_slice(&dom_buf);
    out.extend_from_slice(&user_buf);
    out.extend_from_slice(&ws_buf);

    (out, session_key, anonymous)
}
