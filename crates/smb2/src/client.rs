use crate::{
    guard::{account_fields, clean_share_name, samba_relative_path, to_display_path},
    ntlm::{create_type1_message, create_type3_message, decode_type2_message, decode_utf16le},
    signing::{derive_smb3_signing_key, sign_smb2_packet, sign_smb3_packet},
    spnego::{extract_ntlm_payload, wrap_neg_token_init, wrap_neg_token_resp},
    wire::*,
};
use rand::RngCore;
use std::{
    io::{Read, Write},
    net::{TcpStream, ToSocketAddrs},
    time::Duration,
};
use zeroize::Zeroize;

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
    pub extension: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SmbStat {
    pub size: u64,
    pub is_dir: bool,
    pub mtime_ms: i64,
    pub birthtime_ms: i64,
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

pub struct SmbClient {
    stream: TcpStream,
    dialect: u16,
    session_id: u64,
    tree_id: u32,
    message_id: u64,
    signing_enabled: bool,
    session_key: [u8; 16],
    smb3_signing_key: [u8; 16],
    pub max_read_size: u32,
    pub max_write_size: u32,
    connected: bool,
}

impl Drop for SmbClient {
    fn drop(&mut self) {
        self.disconnect();
        self.session_key.zeroize();
        self.smb3_signing_key.zeroize();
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
        let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
        let _ = stream.set_nodelay(true);

        let mut client = Self {
            stream,
            dialect: DIALECT_SMB2_1,
            session_id: 0,
            tree_id: 0,
            message_id: 0,
            signing_enabled: false,
            session_key: [0u8; 16],
            smb3_signing_key: [0u8; 16],
            max_read_size: 65536,
            max_write_size: 65536,
            connected: true,
        };

        client.negotiate()?;
        client.session_setup(cfg, username, domain)?;
        client.tree_connect(&format!("\\\\{host}\\{share}"))?;
        Ok(client)
    }

    pub fn disconnect(&mut self) {
        if !self.connected {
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
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
    }

    fn next_msg_id(&mut self) -> u64 {
        let id = self.message_id;
        self.message_id += 1;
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

    fn transact(&mut self, mut pkt: Vec<u8>) -> std::result::Result<(u32, Vec<u8>), SmbError> {
        self.sign_if_needed(&mut pkt);
        let len = pkt.len() as u32;
        let mut frame = Vec::with_capacity(4 + pkt.len());
        frame.extend_from_slice(&len.to_be_bytes());
        frame.extend_from_slice(&pkt);
        self.stream
            .write_all(&frame)
            .map_err(|e| SmbError::Network(format!("SMB 发送失败: {e}")))?;

        loop {
            let mut hdr = [0u8; 4];
            self.stream
                .read_exact(&mut hdr)
                .map_err(|e| SmbError::Network(format!("SMB 接收失败: {e}")))?;
            let n = u32::from_be_bytes([0, hdr[1], hdr[2], hdr[3]]) as usize;
            if !(64..=16 * 1024 * 1024).contains(&n) {
                return Err(SmbError::Network(format!("SMB 报文长度异常: {n}")));
            }
            let mut resp = vec![0u8; n];
            self.stream
                .read_exact(&mut resp)
                .map_err(|e| SmbError::Network(format!("SMB 接收报文体失败: {e}")))?;
            if resp[0..4] != SMB2_MAGIC {
                return Err(SmbError::Network(
                    "服务器返回的不是有效的 SMB2/3 报文".into(),
                ));
            }
            let status = u32::from_le_bytes(resp[8..12].try_into().unwrap());
            let flags = u32::from_le_bytes(resp[16..20].try_into().unwrap());
            if status == STATUS_PENDING && (flags & FLAG_ASYNC_COMMAND != 0) {
                continue;
            }
            return Ok((status, resp));
        }
    }

    fn negotiate(&mut self) -> std::result::Result<(), SmbError> {
        let mut guid = [0u8; 16];
        rand::rngs::OsRng.fill_bytes(&mut guid);
        let msg_id = self.next_msg_id();
        let (status, resp) = self.transact(build_negotiate(msg_id, guid))?;
        if status != STATUS_SUCCESS || resp.len() < 128 {
            return Err(SmbError::from_nt_status(status, "SMB 协议协商失败"));
        }
        let sec_mode = u16::from_le_bytes(resp[66..68].try_into().unwrap());
        self.dialect = u16::from_le_bytes(resp[68..70].try_into().unwrap());
        let max_read = u32::from_le_bytes(resp[96..100].try_into().unwrap());
        let max_write = u32::from_le_bytes(resp[100..104].try_into().unwrap());
        self.max_read_size = max_read.clamp(4096, 1024 * 1024);
        self.max_write_size = max_write.clamp(4096, 1024 * 1024);
        if sec_mode & 0x02 != 0 {
            self.signing_enabled = true;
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
        let (status1, resp1) = self.transact(build_session_setup(msg_id, 0, &blob1))?;
        if status1 != STATUS_MORE_PROCESSING_REQUIRED && status1 != STATUS_SUCCESS {
            return Err(SmbError::from_nt_status(status1, "SMB 会话协商失败"));
        }
        if resp1.len() < 72 {
            return Err(SmbError::Network("SMB 会话响应格式无效".into()));
        }
        self.session_id = u64::from_le_bytes(resp1[40..48].try_into().unwrap());
        if status1 == STATUS_SUCCESS {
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
        let (status2, resp2) = self.transact(build_session_setup(msg_id2, sid, &blob3))?;
        if status2 != STATUS_SUCCESS {
            return Err(SmbError::from_nt_status(status2, "SMB 登录认证失败"));
        }
        self.session_id = u64::from_le_bytes(resp2[40..48].try_into().unwrap());
        let sess_flags = if resp2.len() >= 68 {
            u16::from_le_bytes(resp2[66..68].try_into().unwrap())
        } else {
            0
        };
        let is_guest = anonymous || (sess_flags & 0x0001 != 0) || (sess_flags & 0x0002 != 0);
        if !is_guest && self.signing_enabled {
            self.session_key = session_key;
            if self.dialect >= DIALECT_SMB3_0 {
                self.smb3_signing_key = derive_smb3_signing_key(&session_key);
            }
        } else {
            self.signing_enabled = false;
        }
        Ok(())
    }

    fn tree_connect(&mut self, unc_path: &str) -> std::result::Result<(), SmbError> {
        let msg_id = self.next_msg_id();
        let (status, resp) =
            self.transact(build_tree_connect(msg_id, self.session_id, unc_path))?;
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
                let size = u64::from_le_bytes(buf[cursor + 40..cursor + 48].try_into().unwrap());
                let attrs = u32::from_le_bytes(buf[cursor + 56..cursor + 60].try_into().unwrap());
                let name_len =
                    u32::from_le_bytes(buf[cursor + 60..cursor + 64].try_into().unwrap()) as usize;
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

    pub fn rename(&mut self, old_path: &str, new_path: &str) -> std::result::Result<(), SmbError> {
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
        let (status, _) = self.transact(build_set_info_rename(
            msg_id,
            self.tree_id,
            self.session_id,
            fid,
            &new_norm,
        ))?;
        let _ = self.close_file(fid);
        if status != STATUS_SUCCESS {
            return Err(SmbError::from_nt_status(status, "重命名失败"));
        }
        Ok(())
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
        let msg_id = self.next_msg_id();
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
            FILE_SHARE_READ,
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
        let msg_id = self.next_msg_id();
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
}
