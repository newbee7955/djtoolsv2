use crate::{
    guard::{account_fields, clean_share_name, samba_relative_path, to_display_path},
    ntlm::{create_type1_message, create_type3_message, decode_type2_message, decode_utf16le},
    signing::{
        derive_smb311_signing_key, derive_smb3_signing_key, sign_smb2_packet, sign_smb3_packet,
        update_preauth_hash, verify_smb3_signature,
    },
    spnego::{extract_ntlm_payload, wrap_neg_token_init, wrap_neg_token_resp},
    wire::*,
};
use rand::RngCore;
use std::{
    io::{Read, Write},
    net::{TcpStream, ToSocketAddrs},
    time::{Duration, Instant},
};
use zeroize::Zeroize;

const TARGET_STREAM_CREDITS: u32 = 256;

#[derive(Clone)]
pub struct SmbConfig {
    pub host: String,
    pub port: u16,
    pub share: String,
    pub base_path: String,
    pub username: String,
    pub password: String,
    pub domain: String,
    pub timeout_secs: u64,
}

impl std::fmt::Debug for SmbConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SmbConfig")
            .field("port", &self.port)
            .field("has_password", &!self.password.is_empty())
            .finish_non_exhaustive()
    }
}

impl Default for SmbConfig {
    fn default() -> Self {
        Self {
            host: String::new(),
            port: 445,
            share: String::new(),
            base_path: String::new(),
            username: String::new(),
            password: String::new(),
            domain: String::new(),
            timeout_secs: 15,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmbEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub mtime_ms: i64,
    pub birthtime_ms: i64,
    pub change_time_ms: i64,
    pub file_id: u64,
    pub extension: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SmbStat {
    pub size: u64,
    pub is_dir: bool,
    pub mtime_ms: i64,
    pub birthtime_ms: i64,
    pub change_time_ms: i64,
}

pub type SmbFileHandle = [u8; 16];

#[derive(Debug, Clone)]
pub enum SmbError {
    InvalidConfig(String),
    Network(String),
    AuthFailed(u32),
    BadShare(u32),
    AccessDenied(u32),
    NotFound(u32),
    AlreadyExists(u32),
    DirectoryNotEmpty(u32),
    Status(u32, String),
}

impl SmbError {
    pub fn user_message(&self) -> String {
        match self {
            Self::InvalidConfig(m) | Self::Network(m) => m.clone(),
            Self::AuthFailed(status) => format!(
                "服务器拒绝 SMB 登录（STATUS_LOGON_FAILURE，0x{status:08X}），尚未访问共享目录。\n\
                本地账号请留空域，域账号请填 域\\用户名 或单独指定域。请确认账号允许 SMB 登录，并核对 NAS 登录日志。"
            ),
            Self::BadShare(_) => concat!(
                "未找到指定的共享文件夹 (STATUS_BAD_NETWORK_NAME)。",
                "请确认「共享名 (Share)」与服务器上的共享文件夹名称完全一致。"
            )
            .to_string(),
            Self::AccessDenied(_) => {
                "服务器拒绝访问 (STATUS_ACCESS_DENIED)，请检查共享或目录权限".to_string()
            }
            Self::NotFound(_) => "远端路径不存在 (STATUS_OBJECT_NAME_NOT_FOUND)".to_string(),
            Self::AlreadyExists(_) => {
                "目标名称已存在，未覆盖原有条目 (STATUS_OBJECT_NAME_COLLISION)".to_string()
            }
            Self::DirectoryNotEmpty(_) => {
                "文件夹非空，无法删除 (STATUS_DIRECTORY_NOT_EMPTY)".to_string()
            }
            Self::Status(code, ctx) => format!("{ctx} (SMB 状态码 0x{code:08X})"),
        }
    }

    pub fn from_nt_status(status: u32, ctx: &str) -> Self {
        match status {
            STATUS_LOGON_FAILURE => Self::AuthFailed(status),
            STATUS_BAD_NETWORK_NAME => Self::BadShare(status),
            STATUS_ACCESS_DENIED => Self::AccessDenied(status),
            STATUS_OBJECT_NAME_NOT_FOUND | STATUS_OBJECT_PATH_NOT_FOUND => Self::NotFound(status),
            STATUS_OBJECT_NAME_COLLISION => Self::AlreadyExists(status),
            STATUS_DIRECTORY_NOT_EMPTY => Self::DirectoryNotEmpty(status),
            _ => Self::Status(status, ctx.to_string()),
        }
    }
}

impl std::fmt::Display for SmbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.user_message())
    }
}

impl std::error::Error for SmbError {}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn CancelIoEx(hfile: *mut std::ffi::c_void, lpoverlapped: *mut std::ffi::c_void) -> i32;
}

#[cfg(windows)]
#[link(name = "ws2_32")]
extern "system" {
    fn shutdown(s: usize, how: i32) -> i32;
}

struct AbortState {
    aborted: std::sync::atomic::AtomicBool,
    #[cfg(windows)]
    raw: std::sync::Mutex<Option<std::os::windows::io::RawSocket>>,
    #[cfg(windows)]
    aux_raw: std::sync::Mutex<Option<std::os::windows::io::RawSocket>>,
}

impl AbortState {
    fn cancel_io_only(&self) {
        #[cfg(windows)]
        {
            if let Ok(g) = self.raw.lock() {
                if let Some(raw) = *g {
                    unsafe {
                        shutdown(raw as usize, 2); // SD_BOTH
                        CancelIoEx(raw as usize as *mut std::ffi::c_void, std::ptr::null_mut());
                    }
                }
            }
            if let Ok(g) = self.aux_raw.lock() {
                if let Some(raw) = *g {
                    unsafe {
                        shutdown(raw as usize, 2); // SD_BOTH
                        CancelIoEx(raw as usize as *mut std::ffi::c_void, std::ptr::null_mut());
                    }
                }
            }
        }
    }
}

struct AuxSocketGuard<'a>(&'a AbortState);

impl<'a> AuxSocketGuard<'a> {
    fn new(state: &'a AbortState, _stream: &TcpStream) -> Self {
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawSocket;
            if let Ok(mut g) = state.aux_raw.lock() {
                *g = Some(_stream.as_raw_socket());
            }
        }
        Self(state)
    }
}

impl Drop for AuxSocketGuard<'_> {
    fn drop(&mut self) {
        #[cfg(windows)]
        if let Ok(mut g) = self.0.aux_raw.lock() {
            *g = None;
        }
    }
}

#[derive(Clone)]
pub struct SmbAbort(std::sync::Arc<AbortState>);

impl SmbAbort {
    pub fn abort(&self) {
        self.0
            .aborted
            .store(true, std::sync::atomic::Ordering::Release);
        self.0.cancel_io_only();
    }
}

pub struct SmbClient {
    stream: TcpStream,
    abort_state: std::sync::Arc<AbortState>,
    dialect: u16,
    session_id: u64,
    tree_id: u32,
    message_id: u64,
    require_signing: bool,
    signing_enabled: bool,
    is_guest: bool,
    session_key: [u8; 16],
    smb3_signing_key: [u8; 16],
    preauth_hash: [u8; 64],
    supports_large_mtu: bool,
    credits_available: u32,
    pub max_read_size: u32,
    pub max_write_size: u32,
    connected: bool,
    broken: bool,
}

impl Drop for SmbClient {
    fn drop(&mut self) {
        self.disconnect();
        self.clear_abort_raw();
        self.session_key.zeroize();
        self.smb3_signing_key.zeroize();
        self.preauth_hash.zeroize();
    }
}

impl SmbClient {
    pub fn connect(cfg: &SmbConfig) -> std::result::Result<Self, SmbError> {
        let (username, domain) = account_fields(&cfg.username, &cfg.domain)
            .map_err(|e| SmbError::InvalidConfig(e.to_string()))?;
        if username.is_empty() && !cfg.password.is_empty() {
            return Err(SmbError::InvalidConfig(
                "已填写密码，请同时填写用户名".into(),
            ));
        }
        let host = cfg.host.trim();
        if host.is_empty() {
            return Err(SmbError::InvalidConfig(
                "请输入 Samba 服务器主机 IP 或域名".into(),
            ));
        }
        let share =
            clean_share_name(&cfg.share).map_err(|e| SmbError::InvalidConfig(e.to_string()))?;
        let port = if cfg.port == 0 { 445 } else { cfg.port };
        let timeout = Duration::from_secs(cfg.timeout_secs.clamp(3, 120));

        let addrs: Vec<_> = format!("{host}:{port}")
            .to_socket_addrs()
            .map_err(|e| SmbError::Network(format!("无法解析服务器地址 {host}:{port}: {e}")))?
            .collect();
        let addr = addrs
            .into_iter()
            .next()
            .ok_or_else(|| SmbError::Network(format!("无法解析服务器地址 {host}:{port}")))?;

        let stream = TcpStream::connect_timeout(&addr, timeout)
            .map_err(|e| SmbError::Network(format!("无法连接到 {host}:{port}: {e}")))?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(60)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(60)));
        let _ = stream.set_nodelay(true);

        #[cfg(windows)]
        let abort_state = {
            use std::os::windows::io::AsRawSocket;
            std::sync::Arc::new(AbortState {
                aborted: std::sync::atomic::AtomicBool::new(false),
                raw: std::sync::Mutex::new(Some(stream.as_raw_socket())),
                aux_raw: std::sync::Mutex::new(None),
            })
        };
        #[cfg(not(windows))]
        let abort_state = std::sync::Arc::new(AbortState {
            aborted: std::sync::atomic::AtomicBool::new(false),
        });

        let mut client = Self {
            stream,
            abort_state,
            dialect: DIALECT_SMB2_1,
            session_id: 0,
            tree_id: 0,
            message_id: 0,
            require_signing: false,
            signing_enabled: false,
            is_guest: false,
            session_key: [0u8; 16],
            smb3_signing_key: [0u8; 16],
            preauth_hash: [0u8; 64],
            supports_large_mtu: false,
            credits_available: 1,
            max_read_size: 65536,
            max_write_size: 65536,
            connected: true,
            broken: false,
        };

        client.negotiate()?;
        client.session_setup(cfg, username, domain)?;
        client.tree_connect(&format!("\\\\{host}\\{share}"))?;
        Ok(client)
    }

    pub fn is_broken(&self) -> bool {
        self.broken
    }

    pub fn dialect_label(&self) -> &'static str {
        match self.dialect {
            DIALECT_SMB3_1_1 => "SMB 3.1.1",
            DIALECT_SMB3_0_2 => "SMB 3.0.2",
            DIALECT_SMB3_0 => "SMB 3.0",
            DIALECT_SMB2_1 => "SMB 2.1",
            DIALECT_SMB2_0_2 => "SMB 2.0.2",
            _ => "SMB2/3",
        }
    }

    pub fn session_diagnostics(&self) -> String {
        format!(
            "{} (0x{:04X}) large_mtu={} max_w={}K signed={} credits={}",
            self.dialect_label(),
            self.dialect,
            self.supports_large_mtu,
            self.max_write_size / 1024,
            self.signing_enabled,
            self.credits_available
        )
    }

    #[cfg(test)]
    pub(crate) fn credits_available(&self) -> u32 {
        self.credits_available
    }

    fn stream_credits_req(&self, credit_charge: u16) -> u16 {
        let after = self
            .credits_available
            .saturating_sub(u32::from(credit_charge));
        let deficit = TARGET_STREAM_CREDITS.saturating_sub(after);
        (u32::from(credit_charge) + deficit).clamp(u32::from(credit_charge), 256) as u16
    }

    pub fn abort_handle(&self) -> Option<SmbAbort> {
        Some(SmbAbort(self.abort_state.clone()))
    }

    fn clear_abort_raw(&self) {
        #[cfg(windows)]
        if let Ok(mut g) = self.abort_state.raw.lock() {
            *g = None;
        }
    }

    fn mark_broken(&mut self) {
        self.broken = true;
        self.connected = false;
        self.clear_abort_raw();
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
    }

    pub fn disconnect(&mut self) {
        if !self.connected {
            return;
        }
        if self.broken
            || self
                .abort_state
                .aborted
                .load(std::sync::atomic::Ordering::Acquire)
        {
            self.connected = false;
            self.clear_abort_raw();
            let _ = self.stream.shutdown(std::net::Shutdown::Both);
            return;
        }
        self.connected = false;
        if self.tree_id != 0 {
            let msg_id = self.next_msg_id();
            let pkt = build_tree_disconnect(msg_id, self.tree_id, self.session_id);
            let _ = self.send_raw_best_effort(pkt);
            self.tree_id = 0;
        }
        if self.session_id != 0 {
            let msg_id = self.next_msg_id();
            let pkt = build_logoff(msg_id, self.session_id);
            let _ = self.send_raw_best_effort(pkt);
            self.session_id = 0;
        }
        self.clear_abort_raw();
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
    }

    fn next_msg_id(&mut self) -> u64 {
        self.next_msg_id_for_charge(1)
    }

    fn next_msg_id_for_charge(&mut self, credit_charge: u16) -> u64 {
        let id = self.message_id;
        let step = if self.dialect == DIALECT_SMB2_0_2 {
            1
        } else {
            u64::from(credit_charge.max(1))
        };
        self.message_id += step;
        id
    }

    fn sign_if_needed(&self, pkt: &mut [u8]) {
        if !self.signing_enabled {
            return;
        }
        if self.dialect >= DIALECT_SMB3_0 {
            sign_smb3_packet(&self.smb3_signing_key, pkt);
        } else {
            sign_smb2_packet(&self.session_key, pkt);
        }
    }

    fn send_raw_best_effort(&mut self, mut pkt: Vec<u8>) -> std::io::Result<()> {
        self.sign_if_needed(&mut pkt);
        let len = pkt.len() as u32;
        let mut frame = Vec::with_capacity(4 + pkt.len());
        frame.extend_from_slice(&len.to_be_bytes());
        frame.extend_from_slice(&pkt);
        self.stream.write_all(&frame)?;
        self.stream.flush()
    }

    fn prepare_request_frame(
        &mut self,
        mut pkt: Vec<u8>,
    ) -> std::result::Result<(u64, Vec<u8>), SmbError> {
        if self
            .abort_state
            .aborted
            .load(std::sync::atomic::Ordering::Acquire)
        {
            self.mark_broken();
            return Err(SmbError::Network("SMB 连接已断开".into()));
        }
        if self.broken || !self.connected {
            return Err(SmbError::Network("SMB 连接已断开".into()));
        }
        if self.dialect == DIALECT_SMB2_0_2 && pkt.len() >= 8 {
            // SMB 2.0.2 requires CreditCharge to be zero.
            pkt[6..8].copy_from_slice(&0u16.to_le_bytes());
        }
        let msg_id = u64::from_le_bytes(pkt[24..32].try_into().unwrap());
        let charge = if self.dialect == DIALECT_SMB2_0_2 {
            1u32
        } else {
            u16::from_le_bytes(pkt[6..8].try_into().unwrap()).max(1) as u32
        };
        self.sign_if_needed(&mut pkt);
        let len = pkt.len() as u32;
        let mut frame = Vec::with_capacity(4 + pkt.len());
        frame.extend_from_slice(&len.to_be_bytes());
        frame.extend_from_slice(&pkt);
        self.credits_available = self.credits_available.saturating_sub(charge);
        Ok((msg_id, frame))
    }

    fn send_request_frame(&mut self, pkt: Vec<u8>) -> std::result::Result<u64, SmbError> {
        let (msg_id, frame) = self.prepare_request_frame(pkt)?;
        if let Err(e) = self.stream.write_all(&frame) {
            self.mark_broken();
            return Err(SmbError::Network(format!("SMB 发送失败: {e}")));
        }
        Ok(msg_id)
    }

    fn read_response_frame(&mut self) -> std::result::Result<(u64, u32, Vec<u8>), SmbError> {
        loop {
            if self
                .abort_state
                .aborted
                .load(std::sync::atomic::Ordering::Acquire)
            {
                self.mark_broken();
                return Err(SmbError::Network("SMB 连接已断开".into()));
            }
            if self.broken || !self.connected {
                return Err(SmbError::Network("SMB 连接已断开".into()));
            }
            let mut hdr = [0u8; 4];
            if let Err(e) = self.stream.read_exact(&mut hdr) {
                self.mark_broken();
                return Err(SmbError::Network(format!("SMB 接收失败: {e}")));
            }
            if hdr == [0x85, 0, 0, 0] {
                // NetBIOS Session Keep-Alive
                continue;
            }
            if hdr[0] != 0x00 {
                self.mark_broken();
                return Err(SmbError::Network(format!(
                    "SMB 帧类型异常: 0x{:02X}",
                    hdr[0]
                )));
            }
            let n = u32::from_be_bytes([0, hdr[1], hdr[2], hdr[3]]) as usize;
            if !(64..=16 * 1024 * 1024).contains(&n) {
                self.mark_broken();
                return Err(SmbError::Network(format!("SMB 报文长度异常: {n}")));
            }
            let mut resp = vec![0u8; n];
            if let Err(e) = self.stream.read_exact(&mut resp) {
                self.mark_broken();
                return Err(SmbError::Network(format!("SMB 接收报文体失败: {e}")));
            }
            if resp[0..4] != SMB2_MAGIC {
                self.mark_broken();
                return Err(SmbError::Network(
                    "服务器返回的不是有效的 SMB2/3 报文".into(),
                ));
            }
            let status = u32::from_le_bytes(resp[8..12].try_into().unwrap());
            let granted = u16::from_le_bytes(resp[14..16].try_into().unwrap()) as u32;
            let flags = u32::from_le_bytes(resp[16..20].try_into().unwrap());
            let resp_msg_id = u64::from_le_bytes(resp[24..32].try_into().unwrap());
            if resp_msg_id == u64::MAX {
                // Unsolicited server notification (e.g., Oplock/Lease Break)
                continue;
            }
            // MS-SMB2 3.2.5.1.4: accumulate granted credits including STATUS_PENDING interim replies.
            self.credits_available = self.credits_available.saturating_add(granted).min(65535);
            if status == STATUS_PENDING && (flags & FLAG_ASYNC_COMMAND != 0) {
                continue;
            }
            return Ok((resp_msg_id, status, resp));
        }
    }

    fn transact(&mut self, pkt: Vec<u8>) -> std::result::Result<(u32, Vec<u8>), SmbError> {
        let expected_msg_id = self.send_request_frame(pkt)?;
        let (resp_msg_id, status, resp) = self.read_response_frame()?;
        if resp_msg_id != expected_msg_id {
            self.mark_broken();
            return Err(SmbError::Network(format!(
                "SMB 响应序号失步（期望 {expected_msg_id}，收到 {resp_msg_id}）"
            )));
        }
        Ok((status, resp))
    }

    fn negotiate(&mut self) -> std::result::Result<(), SmbError> {
        let mut guid = [0u8; 16];
        let mut salt = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut guid);
        rand::rngs::OsRng.fill_bytes(&mut salt);
        let msg_id = self.next_msg_id();
        let neg_req = build_negotiate_311(msg_id, guid, salt);
        let (status, resp) = self.transact(neg_req.clone())?;
        if status != STATUS_SUCCESS || resp.len() < 128 {
            return Err(SmbError::from_nt_status(status, "SMB 协议协商失败"));
        }
        let sec_mode = u16::from_le_bytes(resp[66..68].try_into().unwrap());
        self.dialect = u16::from_le_bytes(resp[68..70].try_into().unwrap());
        let server_caps = u32::from_le_bytes(resp[88..92].try_into().unwrap());
        let max_read = u32::from_le_bytes(resp[96..100].try_into().unwrap());
        let max_write = u32::from_le_bytes(resp[100..104].try_into().unwrap());
        self.supports_large_mtu =
            self.dialect >= DIALECT_SMB2_1 && (server_caps & CAP_LARGE_MTU != 0);
        if self.supports_large_mtu {
            self.max_read_size = max_read.clamp(4096, 1024 * 1024);
            self.max_write_size = max_write.clamp(4096, 1024 * 1024);
        } else {
            self.max_read_size = max_read.clamp(4096, 65536);
            self.max_write_size = max_write.clamp(4096, 65536);
        }
        self.require_signing = sec_mode & 0x02 != 0;
        if self.dialect == DIALECT_SMB3_1_1 {
            self.preauth_hash = update_preauth_hash(&[0u8; 64], &neg_req);
            self.preauth_hash = update_preauth_hash(&self.preauth_hash, &resp);
        }
        Ok(())
    }

    fn session_setup(
        &mut self,
        cfg: &SmbConfig,
        username: &str,
        domain: &str,
    ) -> std::result::Result<(), SmbError> {
        let type1 = create_type1_message(domain, &cfg.host);
        let blob1 = wrap_neg_token_init(&type1);
        let msg_id = self.next_msg_id();
        let ss1_req = build_session_setup(msg_id, 0, &blob1);
        let (status1, resp1) = self.transact(ss1_req.clone())?;
        if status1 != STATUS_MORE_PROCESSING_REQUIRED && status1 != STATUS_SUCCESS {
            return Err(SmbError::from_nt_status(status1, "SMB 会话协商失败"));
        }
        if resp1.len() < 72 {
            return Err(SmbError::Network("SMB 会话响应格式无效".into()));
        }
        if self.dialect == DIALECT_SMB3_1_1 {
            self.preauth_hash = update_preauth_hash(&self.preauth_hash, &ss1_req);
            if status1 == STATUS_MORE_PROCESSING_REQUIRED {
                self.preauth_hash = update_preauth_hash(&self.preauth_hash, &resp1);
            }
        }
        self.session_id = u64::from_le_bytes(resp1[40..48].try_into().unwrap());
        if status1 == STATUS_SUCCESS {
            self.is_guest = true;
            return Ok(());
        }

        let sec_off = u16::from_le_bytes(resp1[68..70].try_into().unwrap()) as usize;
        let sec_len = u16::from_le_bytes(resp1[70..72].try_into().unwrap()) as usize;
        if sec_off + sec_len > resp1.len() {
            return Err(SmbError::Network("SMB 质询安全缓冲区越界".into()));
        }
        let ntlm_bytes = extract_ntlm_payload(&resp1[sec_off..sec_off + sec_len])
            .map_err(|e| SmbError::Network(e.to_string()))?;
        let type2 =
            decode_type2_message(ntlm_bytes).map_err(|e| SmbError::Network(e.to_string()))?;

        let (type3, session_key, anonymous) =
            create_type3_message(&type2, username, &cfg.password, domain, &cfg.host);
        let blob3 = wrap_neg_token_resp(&type3);
        let msg_id2 = self.next_msg_id();
        let sid = self.session_id;
        let ss2_req = build_session_setup(msg_id2, sid, &blob3);
        let (status2, resp2) = self.transact(ss2_req.clone())?;
        if status2 != STATUS_SUCCESS {
            return Err(SmbError::from_nt_status(status2, "SMB 登录认证失败"));
        }
        if self.dialect == DIALECT_SMB3_1_1 {
            // MS-SMB2 3.2.5.3.1: update preauth hash with final SESSION_SETUP request before key derivation.
            self.preauth_hash = update_preauth_hash(&self.preauth_hash, &ss2_req);
        }
        self.session_id = u64::from_le_bytes(resp2[40..48].try_into().unwrap());
        let sess_flags = if resp2.len() >= 68 {
            u16::from_le_bytes(resp2[66..68].try_into().unwrap())
        } else {
            0
        };
        let is_guest = anonymous || (sess_flags & 0x0001 != 0) || (sess_flags & 0x0002 != 0);
        self.is_guest = is_guest;
        if !is_guest {
            self.session_key = session_key;
            if self.dialect == DIALECT_SMB3_1_1 {
                self.smb3_signing_key = derive_smb311_signing_key(&session_key, &self.preauth_hash);
                let resp_flags = u32::from_le_bytes(resp2[16..20].try_into().unwrap());
                if resp_flags & FLAG_SIGNED != 0
                    && !verify_smb3_signature(&self.smb3_signing_key, &resp2)
                {
                    return Err(SmbError::Network("SMB 3.1.1 会话响应签名校验失败".into()));
                }
            } else if self.dialect >= DIALECT_SMB3_0 && self.require_signing {
                self.smb3_signing_key = derive_smb3_signing_key(&session_key);
            }
            self.signing_enabled = self.require_signing;
        } else {
            self.signing_enabled = false;
        }
        Ok(())
    }

    fn tree_connect(&mut self, unc_path: &str) -> std::result::Result<(), SmbError> {
        let msg_id = self.next_msg_id();
        let mut pkt = build_tree_connect(msg_id, self.session_id, unc_path);
        // MS-SMB2 3.2.4.2.4: SMB 3.1.1 non-guest TREE_CONNECT MUST be signed even when global signing is optional.
        if self.dialect == DIALECT_SMB3_1_1 && !self.is_guest && !self.signing_enabled {
            sign_smb3_packet(&self.smb3_signing_key, &mut pkt);
        }
        let (status, resp) = self.transact(pkt)?;
        if status != STATUS_SUCCESS {
            return Err(SmbError::from_nt_status(status, "连接共享目录失败"));
        }
        self.tree_id = u32::from_le_bytes(resp[36..40].try_into().unwrap());
        Ok(())
    }

    fn norm(&self, rel_path: &str) -> std::result::Result<String, SmbError> {
        samba_relative_path(rel_path).map_err(|e| SmbError::InvalidConfig(e.to_string()))
    }

    fn create_handle(
        &mut self,
        norm_path: &str,
        desired_access: u32,
        file_attributes: u32,
        share_access: u32,
        create_disposition: u32,
        create_options: u32,
        ctx: &str,
    ) -> std::result::Result<(SmbFileHandle, SmbStat), SmbError> {
        let msg_id = self.next_msg_id();
        let pkt = build_create(
            msg_id,
            self.tree_id,
            self.session_id,
            norm_path,
            desired_access,
            file_attributes,
            share_access,
            create_disposition,
            create_options,
        );
        let (status, resp) = self.transact(pkt)?;
        if status != STATUS_SUCCESS || resp.len() < 144 {
            return Err(SmbError::from_nt_status(status, ctx));
        }
        let birthtime = filetime_to_unix_ms(u64::from_le_bytes(resp[72..80].try_into().unwrap()));
        let mtime = filetime_to_unix_ms(u64::from_le_bytes(resp[88..96].try_into().unwrap()));
        let change_time =
            filetime_to_unix_ms(u64::from_le_bytes(resp[96..104].try_into().unwrap()));
        let size = u64::from_le_bytes(resp[112..120].try_into().unwrap());
        let attrs = u32::from_le_bytes(resp[120..124].try_into().unwrap());
        let file_id: SmbFileHandle = resp[128..144].try_into().unwrap();
        Ok((
            file_id,
            SmbStat {
                size,
                is_dir: attrs & FILE_ATTRIBUTE_DIRECTORY != 0,
                mtime_ms: mtime,
                birthtime_ms: birthtime,
                change_time_ms: change_time,
            },
        ))
    }

    pub fn close_file(&mut self, file_id: SmbFileHandle) -> std::result::Result<(), SmbError> {
        let msg_id = self.next_msg_id();
        let (status, _) =
            self.transact(build_close(msg_id, self.tree_id, self.session_id, file_id))?;
        if status != STATUS_SUCCESS {
            return Err(SmbError::from_nt_status(status, "关闭远端句柄失败"));
        }
        Ok(())
    }

    pub fn stat(&mut self, rel_path: &str) -> std::result::Result<SmbStat, SmbError> {
        let norm = self.norm(rel_path)?;
        let (fid, st) = self.create_handle(
            &norm,
            FILE_READ_ATTRIBUTES | SYNCHRONIZE,
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_OPEN,
            0,
            "获取文件属性失败",
        )?;
        let _ = self.close_file(fid);
        Ok(st)
    }

    pub fn list_directory(
        &mut self,
        rel_path: &str,
    ) -> std::result::Result<Vec<SmbEntry>, SmbError> {
        let norm = self.norm(rel_path)?;
        let (fid, _) = self.create_handle(
            &norm,
            FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_OPEN,
            FILE_DIRECTORY_FILE,
            "打开远端目录失败",
        )?;

        let mut entries = Vec::new();
        let mut first = true;
        loop {
            let msg_id = self.next_msg_id();
            let flags = if first { 0x01 } else { 0x00 };
            first = false;
            let (status, resp) = self.transact(build_query_directory(
                msg_id,
                self.tree_id,
                self.session_id,
                fid,
                flags,
                65536,
            ))?;
            if status == STATUS_NO_MORE_FILES {
                break;
            }
            if status != STATUS_SUCCESS || resp.len() < 72 {
                let _ = self.close_file(fid);
                return Err(SmbError::from_nt_status(status, "读取远端目录列表失败"));
            }
            let out_off = u16::from_le_bytes(resp[66..68].try_into().unwrap()) as usize;
            let out_len = u32::from_le_bytes(resp[68..72].try_into().unwrap()) as usize;
            if out_len == 0 || out_off + out_len > resp.len() {
                break;
            }
            let buf = &resp[out_off..out_off + out_len];
            let mut cursor = 0usize;
            while cursor + 104 <= buf.len() {
                let next_off =
                    u32::from_le_bytes(buf[cursor..cursor + 4].try_into().unwrap()) as usize;
                let birthtime = filetime_to_unix_ms(u64::from_le_bytes(
                    buf[cursor + 8..cursor + 16].try_into().unwrap(),
                ));
                let mtime = filetime_to_unix_ms(u64::from_le_bytes(
                    buf[cursor + 24..cursor + 32].try_into().unwrap(),
                ));
                let change_time = filetime_to_unix_ms(u64::from_le_bytes(
                    buf[cursor + 32..cursor + 40].try_into().unwrap(),
                ));
                let size = u64::from_le_bytes(buf[cursor + 40..cursor + 48].try_into().unwrap());
                let attrs = u32::from_le_bytes(buf[cursor + 56..cursor + 60].try_into().unwrap());
                let name_len =
                    u32::from_le_bytes(buf[cursor + 60..cursor + 64].try_into().unwrap()) as usize;
                let file_id =
                    u64::from_le_bytes(buf[cursor + 96..cursor + 104].try_into().unwrap());
                if cursor + 104 + name_len <= buf.len() {
                    let name = decode_utf16le(&buf[cursor + 104..cursor + 104 + name_len]);
                    if name != "." && name != ".." && !name.is_empty() {
                        let is_dir = attrs & FILE_ATTRIBUTE_DIRECTORY != 0;
                        let item_smb_path = if norm.is_empty() {
                            name.clone()
                        } else {
                            format!("{norm}\\{name}")
                        };
                        let extension = if is_dir {
                            String::new()
                        } else {
                            std::path::Path::new(&name)
                                .extension()
                                .and_then(|s| s.to_str())
                                .map(|s| s.to_ascii_lowercase())
                                .unwrap_or_default()
                        };
                        entries.push(SmbEntry {
                            name,
                            path: to_display_path(&item_smb_path),
                            is_dir,
                            size: if is_dir { 0 } else { size },
                            mtime_ms: mtime,
                            birthtime_ms: birthtime,
                            change_time_ms: change_time,
                            file_id,
                            extension,
                        });
                    }
                }
                if next_off == 0 {
                    break;
                }
                cursor += next_off;
            }
        }
        let _ = self.close_file(fid);
        entries.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        Ok(entries)
    }

    pub fn create_directory(&mut self, rel_path: &str) -> std::result::Result<(), SmbError> {
        let norm = self.norm(rel_path)?;
        if norm.is_empty() {
            return Err(SmbError::InvalidConfig("请输入有效的文件夹名称".into()));
        }
        let (fid, _) = self.create_handle(
            &norm,
            FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
            FILE_ATTRIBUTE_DIRECTORY,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_CREATE,
            FILE_DIRECTORY_FILE,
            "创建远端文件夹失败",
        )?;
        self.close_file(fid)
    }

    pub fn ensure_directory_all(&mut self, rel_path: &str) -> std::result::Result<(), SmbError> {
        let norm = self.norm(rel_path)?;
        if norm.is_empty() {
            return Ok(());
        }
        let mut acc = String::new();
        for seg in norm.split('\\').filter(|s| !s.is_empty()) {
            if !acc.is_empty() {
                acc.push('\\');
            }
            acc.push_str(seg);
            match self.create_directory(&acc) {
                Ok(()) | Err(SmbError::AlreadyExists(_)) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    pub fn rename(&mut self, old_path: &str, new_path: &str) -> std::result::Result<(), SmbError> {
        self.rename_replace(old_path, new_path, false)
    }

    pub fn rename_replace(
        &mut self,
        old_path: &str,
        new_path: &str,
        replace_if_exists: bool,
    ) -> std::result::Result<(), SmbError> {
        let old_norm = self.norm(old_path)?;
        let new_norm = self.norm(new_path)?;
        if old_norm.is_empty() || new_norm.is_empty() {
            return Err(SmbError::InvalidConfig("重命名路径不能为空".into()));
        }
        let (fid, _) = self.create_handle(
            &old_norm,
            DELETE | SYNCHRONIZE,
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_OPEN,
            0,
            "打开重命名目标失败",
        )?;
        let msg_id = self.next_msg_id();
        let (status, _) = self.transact(build_set_info_rename_replace(
            msg_id,
            self.tree_id,
            self.session_id,
            fid,
            &new_norm,
            replace_if_exists,
        ))?;
        let _ = self.close_file(fid);
        if status != STATUS_SUCCESS {
            return Err(SmbError::from_nt_status(status, "重命名失败"));
        }
        Ok(())
    }

    pub fn set_end_of_file(
        &mut self,
        file_id: SmbFileHandle,
        size: u64,
    ) -> std::result::Result<(), SmbError> {
        let msg_id = self.next_msg_id();
        let (status, _) = self.transact(build_set_info_eof(
            msg_id,
            self.tree_id,
            self.session_id,
            file_id,
            size,
        ))?;
        if status != STATUS_SUCCESS {
            return Err(SmbError::from_nt_status(status, "预分配远端文件大小失败"));
        }
        Ok(())
    }

    pub fn set_mtime(
        &mut self,
        rel_path: &str,
        mtime_ms: i64,
    ) -> std::result::Result<(), SmbError> {
        if mtime_ms <= 0 {
            return Ok(());
        }
        let norm = self.norm(rel_path)?;
        if norm.is_empty() {
            return Ok(());
        }
        let (fid, _) = self.create_handle(
            &norm,
            FILE_WRITE_ATTRIBUTES | SYNCHRONIZE,
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_OPEN,
            FILE_NON_DIRECTORY_FILE,
            "打开文件属性失败",
        )?;
        let msg_id = self.next_msg_id();
        let (status, _) = self.transact(build_set_info_basic_mtime(
            msg_id,
            self.tree_id,
            self.session_id,
            fid,
            mtime_ms,
        ))?;
        let _ = self.close_file(fid);
        if status != STATUS_SUCCESS {
            return Err(SmbError::from_nt_status(status, "设置修改时间失败"));
        }
        Ok(())
    }

    pub fn delete_if_exists(&mut self, rel_path: &str) -> std::result::Result<(), SmbError> {
        match self.delete_item(rel_path, false) {
            Ok(()) | Err(SmbError::NotFound(_)) => Ok(()),
            Err(e) => Err(e),
        }
    }

    pub fn delete_item(
        &mut self,
        rel_path: &str,
        is_dir: bool,
    ) -> std::result::Result<(), SmbError> {
        let norm = self.norm(rel_path)?;
        if norm.is_empty() {
            return Err(SmbError::InvalidConfig("不能删除共享根目录".into()));
        }
        let opts = if is_dir {
            FILE_DIRECTORY_FILE
        } else {
            FILE_NON_DIRECTORY_FILE
        };
        let (fid, _) = self.create_handle(
            &norm,
            DELETE | SYNCHRONIZE,
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_OPEN,
            opts,
            "打开删除目标失败",
        )?;
        let msg_id = self.next_msg_id();
        let (status, _) = self.transact(build_set_info_disposition(
            msg_id,
            self.tree_id,
            self.session_id,
            fid,
            true,
        ))?;
        let _ = self.close_file(fid);
        if status != STATUS_SUCCESS {
            return Err(SmbError::from_nt_status(status, "删除远端条目失败"));
        }
        Ok(())
    }

    pub fn open_read(
        &mut self,
        rel_path: &str,
    ) -> std::result::Result<(SmbFileHandle, u64), SmbError> {
        let norm = self.norm(rel_path)?;
        if norm.is_empty() {
            return Err(SmbError::InvalidConfig("文件路径无效".into()));
        }
        let (fid, st) = self.create_handle(
            &norm,
            FILE_READ_DATA | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_OPEN,
            FILE_NON_DIRECTORY_FILE,
            "打开远端文件读取失败",
        )?;
        Ok((fid, st.size))
    }

    pub fn read_at(
        &mut self,
        file_id: SmbFileHandle,
        offset: u64,
        len: u32,
    ) -> std::result::Result<Vec<u8>, SmbError> {
        let want = len.min(self.max_read_size).max(1);
        let credit_charge =
            ((want as u64).saturating_sub(1) / 65536 + 1).min(u16::MAX as u64) as u16;
        let msg_id = self.next_msg_id_for_charge(credit_charge);
        let (status, resp) = self.transact(build_read(
            msg_id,
            self.tree_id,
            self.session_id,
            file_id,
            offset,
            want,
        ))?;
        if status == STATUS_END_OF_FILE {
            return Ok(Vec::new());
        }
        if status != STATUS_SUCCESS || resp.len() < 80 {
            return Err(SmbError::from_nt_status(status, "读取远端文件数据失败"));
        }
        let data_off = resp[66] as usize;
        let data_len = u32::from_le_bytes(resp[68..72].try_into().unwrap()) as usize;
        if data_len == 0 {
            return Ok(Vec::new());
        }
        if data_off + data_len > resp.len() {
            return Err(SmbError::Network("SMB 读取响应偏移越界".into()));
        }
        Ok(resp[data_off..data_off + data_len].to_vec())
    }

    pub fn read_range(
        &mut self,
        rel_path: &str,
        offset: u64,
        max_bytes: u64,
    ) -> std::result::Result<(Vec<u8>, u64), SmbError> {
        let (fid, total_size) = self.open_read(rel_path)?;
        let limit = total_size.saturating_sub(offset).min(max_bytes);
        let mut out = Vec::with_capacity(limit.min(8 * 1024 * 1024) as usize);
        let mut pos = offset;
        let end = offset + limit;
        while pos < end {
            let chunk_len = (end - pos).min(self.max_read_size.min(65536) as u64) as u32;
            match self.read_at(fid, pos, chunk_len) {
                Ok(chunk) if chunk.is_empty() => break,
                Ok(chunk) => {
                    pos += chunk.len() as u64;
                    out.extend_from_slice(&chunk);
                }
                Err(e) => {
                    let _ = self.close_file(fid);
                    return Err(e);
                }
            }
        }
        let _ = self.close_file(fid);
        Ok((out, total_size))
    }

    pub fn open_write(
        &mut self,
        rel_path: &str,
        overwrite: bool,
    ) -> std::result::Result<SmbFileHandle, SmbError> {
        let norm = self.norm(rel_path)?;
        if norm.is_empty() {
            return Err(SmbError::InvalidConfig("写入文件路径无效".into()));
        }
        let disposition = if overwrite {
            FILE_OVERWRITE_IF
        } else {
            FILE_CREATE
        };
        let (fid, _) = self.create_handle(
            &norm,
            FILE_WRITE_DATA | FILE_APPEND_DATA | FILE_WRITE_ATTRIBUTES | SYNCHRONIZE,
            FILE_ATTRIBUTE_NORMAL,
            FILE_SHARE_READ | FILE_SHARE_DELETE,
            disposition,
            FILE_NON_DIRECTORY_FILE,
            "创建或打开远端写入文件失败",
        )?;
        Ok(fid)
    }

    pub fn write_at(
        &mut self,
        file_id: SmbFileHandle,
        offset: u64,
        data: &[u8],
    ) -> std::result::Result<u32, SmbError> {
        if data.is_empty() {
            return Ok(0);
        }
        let chunk = &data[..data.len().min(self.max_write_size as usize)];
        let credit_charge =
            ((chunk.len() as u64).saturating_sub(1) / 65536 + 1).min(u16::MAX as u64) as u16;
        let msg_id = self.next_msg_id_for_charge(credit_charge);
        let (status, resp) = self.transact(build_write(
            msg_id,
            self.tree_id,
            self.session_id,
            file_id,
            offset,
            chunk,
        ))?;
        if status != STATUS_SUCCESS || resp.len() < 72 {
            return Err(SmbError::from_nt_status(status, "写入远端文件失败"));
        }
        let written = u32::from_le_bytes(resp[68..72].try_into().unwrap());
        Ok(written)
    }

    pub fn write_stream<E>(
        &mut self,
        file_id: SmbFileHandle,
        max_chunk: usize,
        max_in_flight_bytes: usize,
        mut next_chunk: impl FnMut(&mut [u8]) -> std::result::Result<usize, E>,
        mut on_acked: impl FnMut(u64) -> std::result::Result<(), E>,
        mut map_smb: impl FnMut(SmbError, u64) -> E,
    ) -> std::result::Result<u64, E> {
        let mut max_chunk_cap = (self.max_write_size as usize).clamp(4096, max_chunk.max(4096));
        if !self.supports_large_mtu {
            max_chunk_cap = max_chunk_cap.min(65536);
        }
        let max_window = max_in_flight_bytes.max(max_chunk_cap);
        // Start conservatively (128 KiB chunks, 256 KiB window) so severely degraded links
        // report progress quickly instead of timing out at 0 B; fast links ramp to full
        // 1 MiB x 8 MiB after the first ACK (~0.3s on 450 KB/s, <2ms on LAN).
        let mut active_chunk = max_chunk_cap.min(128 * 1024);
        let mut active_window = max_window.min(256 * 1024).max(active_chunk);
        let max_in_flight_reqs = 16usize;

        let writer_stream = match self.stream.try_clone() {
            Ok(s) => s,
            Err(e) => {
                self.mark_broken();
                return Err(map_smb(
                    SmbError::Network(format!("SMB 克隆写入通道失败: {e}")),
                    0,
                ));
            }
        };
        let abort_for_guard = self.abort_state.clone();
        let _aux_guard = AuxSocketGuard::new(&abort_for_guard, &writer_stream);
        let abort_for_writer = self.abort_state.clone();
        let writer_ref = &writer_stream;
        let writer_err: std::sync::Mutex<Option<std::io::Error>> = std::sync::Mutex::new(None);
        let writer_err_ref = &writer_err;

        let body_res = std::thread::scope(|s| {
            let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(32);
            s.spawn(move || {
                let mut ws = writer_ref;
                while let Ok(frame) = rx.recv() {
                    if let Err(e) = ws.write_all(&frame) {
                        if let Ok(mut g) = writer_err_ref.lock() {
                            *g = Some(e);
                        }
                        abort_for_writer.cancel_io_only();
                        break;
                    }
                }
            });

            let run_res = (|| -> std::result::Result<u64, E> {
                let mut next_offset = 0u64;
                let mut acked_bytes = 0u64;
                let mut in_flight_bytes = 0usize;
                let mut eof = false;
                let mut last_ack_at = Instant::now();
                let mut pending: std::collections::HashMap<u64, (u64, Vec<u8>)> =
                    std::collections::HashMap::new();
                let mut retry_queue: std::collections::VecDeque<(u64, Vec<u8>)> =
                    std::collections::VecDeque::new();
                let mut scratch = vec![0u8; max_chunk_cap];

                while !eof || !retry_queue.is_empty() || !pending.is_empty() {
                    while pending.len() < max_in_flight_reqs
                        && (pending.is_empty() || in_flight_bytes < active_window)
                    {
                        if !pending.is_empty() && self.credits_available == 0 {
                            break;
                        }
                        let avail_credits = self.credits_available.max(1) as usize;
                        let credit_cap = if self.supports_large_mtu {
                            avail_credits.saturating_mul(65536)
                        } else {
                            65536
                        };
                        let want = active_chunk.min(credit_cap);
                        let (off, data) = if let Some((ro, mut rd)) = retry_queue.pop_front() {
                            if rd.len() > want {
                                let rem = rd.split_off(want);
                                retry_queue.push_front((ro + want as u64, rem));
                            }
                            (ro, rd)
                        } else if !eof {
                            match next_chunk(&mut scratch[..want]) {
                                Ok(0) => {
                                    eof = true;
                                    break;
                                }
                                Ok(n) => {
                                    let off = next_offset;
                                    next_offset += n as u64;
                                    (off, scratch[..n].to_vec())
                                }
                                Err(e) => return Err(e),
                            }
                        } else {
                            break;
                        };

                        let credit_charge = ((data.len() as u64).saturating_sub(1) / 65536 + 1)
                            .min(u16::MAX as u64)
                            as u16;
                        let credits_req = self.stream_credits_req(credit_charge);
                        let msg_id = self.next_msg_id_for_charge(credit_charge);
                        let pkt = build_write_with_credits(
                            msg_id,
                            self.tree_id,
                            self.session_id,
                            file_id,
                            off,
                            &data,
                            credits_req,
                        );
                        let (prepared_id, frame) = match self.prepare_request_frame(pkt) {
                            Ok(v) => v,
                            Err(e) => return Err(map_smb(e, acked_bytes)),
                        };
                        if tx.send(frame).is_err() {
                            let msg = writer_err
                                .lock()
                                .ok()
                                .and_then(|g| g.as_ref().map(|e| format!("SMB 发送失败: {e}")))
                                .unwrap_or_else(|| "SMB 写入通道已断开".into());
                            self.mark_broken();
                            return Err(map_smb(SmbError::Network(msg), acked_bytes));
                        }
                        in_flight_bytes += data.len();
                        pending.insert(prepared_id, (off, data));
                    }

                    if !pending.is_empty() {
                        let (resp_mid, status, resp) = match self.read_response_frame() {
                            Ok(v) => v,
                            Err(e) => {
                                let send_err = writer_err
                                    .lock()
                                    .ok()
                                    .and_then(|g| g.as_ref().map(|we| we.to_string()));
                                if let Some(we) = send_err {
                                    return Err(map_smb(
                                        SmbError::Network(format!("SMB 发送失败: {we}")),
                                        acked_bytes,
                                    ));
                                }
                                return Err(map_smb(e, acked_bytes));
                            }
                        };
                        let Some((off, data)) = pending.remove(&resp_mid) else {
                            self.mark_broken();
                            return Err(map_smb(
                                SmbError::Network(format!("SMB 写入响应序号未知: {resp_mid}")),
                                acked_bytes,
                            ));
                        };
                        in_flight_bytes = in_flight_bytes.saturating_sub(data.len());
                        if status != STATUS_SUCCESS || resp.len() < 72 {
                            return Err(map_smb(
                                SmbError::from_nt_status(status, "写入远端文件失败"),
                                acked_bytes,
                            ));
                        }
                        let written = u32::from_le_bytes(resp[68..72].try_into().unwrap()) as usize;
                        if written == 0 || written > data.len() {
                            return Err(map_smb(
                                SmbError::Network(format!("远端写入返回异常字节数: {written}")),
                                acked_bytes,
                            ));
                        }
                        acked_bytes += written as u64;
                        let dt = last_ack_at.elapsed().as_secs_f64().max(0.01);
                        let rate = written as f64 / dt;
                        last_ack_at = Instant::now();
                        if rate >= 192.0 * 1024.0 {
                            active_chunk = max_chunk_cap;
                            active_window = max_window;
                        } else if rate >= 64.0 * 1024.0 {
                            active_chunk = max_chunk_cap.min(256 * 1024);
                            active_window = max_window.min(2 * 1024 * 1024).max(active_chunk);
                        } else {
                            active_chunk = max_chunk_cap.min(65_536);
                            active_window = max_window.min(131_072).max(active_chunk);
                        }
                        if written < data.len() {
                            retry_queue.push_back((off + written as u64, data[written..].to_vec()));
                        }
                        on_acked(acked_bytes)?;
                    }
                }
                Ok(acked_bytes)
            })();

            drop(tx);
            if run_res.is_err() {
                self.abort_state.cancel_io_only();
                self.mark_broken();
            }
            run_res
        });

        drop(_aux_guard);
        drop(writer_stream);
        body_res
    }

    pub fn read_stream<E>(
        &mut self,
        file_id: SmbFileHandle,
        total_size: u64,
        max_chunk: usize,
        max_in_flight_bytes: usize,
        mut on_chunk: impl FnMut(&[u8], u64) -> std::result::Result<(), E>,
        mut map_smb: impl FnMut(SmbError, u64) -> E,
    ) -> std::result::Result<u64, E> {
        let mut chunk_cap = (self.max_read_size as usize).clamp(4096, max_chunk.max(4096));
        if !self.supports_large_mtu {
            chunk_cap = chunk_cap.min(65536);
        }
        let in_flight_byte_cap = max_in_flight_bytes.max(chunk_cap);
        let max_in_flight_reqs = 16usize;

        let mut next_req_offset = 0u64;
        let mut next_emit_offset = 0u64;
        let mut in_flight_bytes = 0usize;
        let mut eof_hit = false;
        let mut pending: std::collections::HashMap<u64, (u64, u32)> =
            std::collections::HashMap::new();
        let mut completed: std::collections::BTreeMap<u64, Vec<u8>> =
            std::collections::BTreeMap::new();
        let mut retry_ranges: std::collections::VecDeque<(u64, u32)> =
            std::collections::VecDeque::new();

        while !pending.is_empty()
            || !retry_ranges.is_empty()
            || (!eof_hit && next_req_offset < total_size)
        {
            while pending.len() < max_in_flight_reqs
                && (pending.is_empty() || in_flight_bytes < in_flight_byte_cap)
            {
                if !pending.is_empty() && self.credits_available == 0 {
                    break;
                }
                let avail_credits = self.credits_available.max(1) as usize;
                let credit_cap = if self.supports_large_mtu {
                    avail_credits.saturating_mul(65536)
                } else {
                    65536
                };
                let want = chunk_cap.min(credit_cap);
                let (off, req_len) = if let Some((ro, mut rlen)) = retry_ranges.pop_front() {
                    if rlen as usize > want {
                        let rem = rlen - want as u32;
                        rlen = want as u32;
                        retry_ranges.push_front((ro + rlen as u64, rem));
                    }
                    (ro, rlen)
                } else if !eof_hit && next_req_offset < total_size {
                    let rem = total_size - next_req_offset;
                    let len = rem.min(want as u64) as u32;
                    let off = next_req_offset;
                    next_req_offset += len as u64;
                    (off, len)
                } else {
                    break;
                };
                let credit_charge =
                    ((req_len as u64).saturating_sub(1) / 65536 + 1).min(u16::MAX as u64) as u16;
                let credits_req = self.stream_credits_req(credit_charge);
                let msg_id = self.next_msg_id_for_charge(credit_charge);
                let pkt = build_read_with_credits(
                    msg_id,
                    self.tree_id,
                    self.session_id,
                    file_id,
                    off,
                    req_len,
                    credits_req,
                );
                if let Err(e) = self.send_request_frame(pkt) {
                    return Err(map_smb(e, next_emit_offset));
                }
                in_flight_bytes += req_len as usize;
                pending.insert(msg_id, (off, req_len));
            }

            if !pending.is_empty() {
                let (resp_mid, status, resp) = match self.read_response_frame() {
                    Ok(v) => v,
                    Err(e) => return Err(map_smb(e, next_emit_offset)),
                };
                let Some((off, req_len)) = pending.remove(&resp_mid) else {
                    self.mark_broken();
                    return Err(map_smb(
                        SmbError::Network(format!("SMB 读取响应序号未知: {resp_mid}")),
                        next_emit_offset,
                    ));
                };
                in_flight_bytes = in_flight_bytes.saturating_sub(req_len as usize);
                if status == STATUS_END_OF_FILE {
                    eof_hit = true;
                } else {
                    if status != STATUS_SUCCESS || resp.len() < 80 {
                        if !pending.is_empty() {
                            self.mark_broken();
                        }
                        return Err(map_smb(
                            SmbError::from_nt_status(status, "读取远端文件数据失败"),
                            next_emit_offset,
                        ));
                    }
                    let data_off = resp[66] as usize;
                    let data_len = u32::from_le_bytes(resp[68..72].try_into().unwrap()) as usize;
                    if data_len == 0 {
                        eof_hit = true;
                    } else {
                        if data_off + data_len > resp.len() {
                            if !pending.is_empty() {
                                self.mark_broken();
                            }
                            return Err(map_smb(
                                SmbError::Network("SMB 读取响应偏移越界".into()),
                                next_emit_offset,
                            ));
                        }
                        completed.insert(off, resp[data_off..data_off + data_len].to_vec());
                        if data_len < req_len as usize && !eof_hit {
                            retry_ranges
                                .push_back((off + data_len as u64, req_len - data_len as u32));
                        }
                    }
                }
                while let Some(buf) = completed.remove(&next_emit_offset) {
                    next_emit_offset += buf.len() as u64;
                    if let Err(e) = on_chunk(&buf, next_emit_offset) {
                        if !pending.is_empty() {
                            self.mark_broken();
                        }
                        return Err(e);
                    }
                }
            }
        }
        Ok(next_emit_offset)
    }
}
