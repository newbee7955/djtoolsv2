use crate::ntlm::utf16le;

pub const SMB2_MAGIC: [u8; 4] = [0xFE, b'S', b'M', b'B'];

pub const CMD_NEGOTIATE: u16 = 0x0000;
pub const CMD_SESSION_SETUP: u16 = 0x0001;
pub const CMD_LOGOFF: u16 = 0x0002;
pub const CMD_TREE_CONNECT: u16 = 0x0003;
pub const CMD_TREE_DISCONNECT: u16 = 0x0004;
pub const CMD_CREATE: u16 = 0x0005;
pub const CMD_CLOSE: u16 = 0x0006;
pub const CMD_READ: u16 = 0x0008;
pub const CMD_WRITE: u16 = 0x0009;
pub const CMD_QUERY_DIRECTORY: u16 = 0x000E;
pub const CMD_SET_INFO: u16 = 0x0011;

pub const FLAG_SERVER_TO_REDIR: u32 = 0x0000_0001;
pub const FLAG_ASYNC_COMMAND: u32 = 0x0000_0002;
pub const FLAG_SIGNED: u32 = 0x0000_0008;

pub const STATUS_SUCCESS: u32 = 0x0000_0000;
pub const STATUS_PENDING: u32 = 0x0000_0103;
pub const STATUS_NO_MORE_FILES: u32 = 0x8000_0006;
pub const STATUS_END_OF_FILE: u32 = 0xC000_0011;
pub const STATUS_MORE_PROCESSING_REQUIRED: u32 = 0xC000_0016;
pub const STATUS_ACCESS_DENIED: u32 = 0xC000_0022;
pub const STATUS_OBJECT_NAME_NOT_FOUND: u32 = 0xC000_0034;
pub const STATUS_OBJECT_NAME_COLLISION: u32 = 0xC000_0035;
pub const STATUS_OBJECT_PATH_NOT_FOUND: u32 = 0xC000_003A;
pub const STATUS_LOGON_FAILURE: u32 = 0xC000_006D;
pub const STATUS_BAD_NETWORK_NAME: u32 = 0xC000_00CC;
pub const STATUS_DIRECTORY_NOT_EMPTY: u32 = 0xC000_0101;
pub const STATUS_NOT_A_DIRECTORY: u32 = 0xC000_0103;

pub const FILE_READ_DATA: u32 = 0x0000_0001;
pub const FILE_LIST_DIRECTORY: u32 = 0x0000_0001;
pub const FILE_WRITE_DATA: u32 = 0x0000_0002;
pub const FILE_APPEND_DATA: u32 = 0x0000_0004;
pub const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
pub const FILE_WRITE_ATTRIBUTES: u32 = 0x0000_0100;
pub const DELETE: u32 = 0x0001_0000;
pub const SYNCHRONIZE: u32 = 0x0010_0000;

pub const FILE_SHARE_READ: u32 = 0x0000_0001;
pub const FILE_SHARE_WRITE: u32 = 0x0000_0002;
pub const FILE_SHARE_DELETE: u32 = 0x0000_0004;

pub const FILE_OPEN: u32 = 1;
pub const FILE_CREATE: u32 = 2;
pub const FILE_OVERWRITE_IF: u32 = 5;

pub const FILE_DIRECTORY_FILE: u32 = 0x0000_0001;
pub const FILE_NON_DIRECTORY_FILE: u32 = 0x0000_0040;
pub const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x0000_0010;
pub const FILE_ATTRIBUTE_NORMAL: u32 = 0x0000_0080;

pub const DIALECT_SMB2_0_2: u16 = 0x0202;
pub const DIALECT_SMB2_1: u16 = 0x0210;
pub const DIALECT_SMB3_0: u16 = 0x0300;
pub const DIALECT_SMB3_0_2: u16 = 0x0302;
pub const DIALECT_SMB3_1_1: u16 = 0x0311;

pub const CAP_DFS: u32 = 0x0000_0001;
pub const CAP_LEASING: u32 = 0x0000_0002;
pub const CAP_LARGE_MTU: u32 = 0x0000_0004;

pub const NEG_CTX_PREAUTH_INTEGRITY: u16 = 0x0001;
pub const PREAUTH_HASH_SHA512: u16 = 0x0001;

pub const DEFAULT_CREDITS_REQ: u16 = 128;

pub fn build_header(
    command: u16,
    credit_charge: u16,
    credits_req: u16,
    message_id: u64,
    tree_id: u32,
    session_id: u64,
) -> Vec<u8> {
    let mut h = vec![0u8; 64];
    h[0..4].copy_from_slice(&SMB2_MAGIC);
    h[4..6].copy_from_slice(&64u16.to_le_bytes());
    h[6..8].copy_from_slice(&credit_charge.to_le_bytes());
    h[12..14].copy_from_slice(&command.to_le_bytes());
    h[14..16].copy_from_slice(&credits_req.to_le_bytes());
    h[24..32].copy_from_slice(&message_id.to_le_bytes());
    h[36..40].copy_from_slice(&tree_id.to_le_bytes());
    h[40..48].copy_from_slice(&session_id.to_le_bytes());
    h
}

pub fn build_negotiate(message_id: u64, client_guid: [u8; 16]) -> Vec<u8> {
    build_negotiate_311(message_id, client_guid, [0u8; 32])
}

pub fn build_negotiate_311(
    message_id: u64,
    client_guid: [u8; 16],
    preauth_salt: [u8; 32],
) -> Vec<u8> {
    let mut pkt = build_header(CMD_NEGOTIATE, 0, DEFAULT_CREDITS_REQ, message_id, 0, 0);
    pkt.extend_from_slice(&36u16.to_le_bytes()); // StructureSize
    pkt.extend_from_slice(&5u16.to_le_bytes()); // DialectCount
    pkt.extend_from_slice(&1u16.to_le_bytes()); // SecurityMode: signing enabled
    pkt.extend_from_slice(&0u16.to_le_bytes()); // Reserved
    pkt.extend_from_slice(&(CAP_DFS | CAP_LEASING | CAP_LARGE_MTU).to_le_bytes()); // Capabilities (no encryption)
    pkt.extend_from_slice(&client_guid);
    pkt.extend_from_slice(&112u32.to_le_bytes()); // NegotiateContextOffset (8-byte aligned: 64 + 36 + 10 + 2)
    pkt.extend_from_slice(&1u16.to_le_bytes()); // NegotiateContextCount
    pkt.extend_from_slice(&0u16.to_le_bytes()); // Reserved2
    for d in [
        DIALECT_SMB2_0_2,
        DIALECT_SMB2_1,
        DIALECT_SMB3_0,
        DIALECT_SMB3_0_2,
        DIALECT_SMB3_1_1,
    ] {
        pkt.extend_from_slice(&d.to_le_bytes());
    }
    pkt.extend_from_slice(&[0u8; 2]); // Pad to offset 112
                                      // SMB2_PREAUTH_INTEGRITY_CAPABILITIES (MS-SMB2 2.2.3.1.1)
    pkt.extend_from_slice(&NEG_CTX_PREAUTH_INTEGRITY.to_le_bytes());
    pkt.extend_from_slice(&38u16.to_le_bytes()); // DataLength: 2 + 2 + 2 + 32
    pkt.extend_from_slice(&0u32.to_le_bytes()); // Reserved
    pkt.extend_from_slice(&1u16.to_le_bytes()); // HashAlgorithmCount
    pkt.extend_from_slice(&32u16.to_le_bytes()); // SaltLength
    pkt.extend_from_slice(&PREAUTH_HASH_SHA512.to_le_bytes()); // SHA-512
    pkt.extend_from_slice(&preauth_salt);
    pkt
}

pub fn build_session_setup(message_id: u64, session_id: u64, security_blob: &[u8]) -> Vec<u8> {
    let mut pkt = build_header(
        CMD_SESSION_SETUP,
        0,
        DEFAULT_CREDITS_REQ,
        message_id,
        0,
        session_id,
    );
    pkt.extend_from_slice(&25u16.to_le_bytes()); // StructureSize
    pkt.push(0); // Flags
    pkt.push(1); // SecurityMode
    pkt.extend_from_slice(&0u32.to_le_bytes()); // Capabilities
    pkt.extend_from_slice(&0u32.to_le_bytes()); // Channel
    pkt.extend_from_slice(&88u16.to_le_bytes()); // SecurityBufferOffset
    pkt.extend_from_slice(&(security_blob.len() as u16).to_le_bytes());
    pkt.extend_from_slice(&0u64.to_le_bytes()); // PreviousSessionId
    pkt.extend_from_slice(security_blob);
    pkt
}

pub fn build_tree_connect(message_id: u64, session_id: u64, unc_path: &str) -> Vec<u8> {
    let mut pkt = build_header(
        CMD_TREE_CONNECT,
        1,
        DEFAULT_CREDITS_REQ,
        message_id,
        0,
        session_id,
    );
    let path_bytes = utf16le(unc_path);
    pkt.extend_from_slice(&9u16.to_le_bytes()); // StructureSize
    pkt.extend_from_slice(&0u16.to_le_bytes()); // Flags
    pkt.extend_from_slice(&72u16.to_le_bytes()); // PathOffset
    pkt.extend_from_slice(&(path_bytes.len() as u16).to_le_bytes());
    pkt.extend_from_slice(&path_bytes);
    pkt
}

pub fn build_tree_disconnect(message_id: u64, tree_id: u32, session_id: u64) -> Vec<u8> {
    let mut pkt = build_header(
        CMD_TREE_DISCONNECT,
        1,
        DEFAULT_CREDITS_REQ,
        message_id,
        tree_id,
        session_id,
    );
    pkt.extend_from_slice(&4u16.to_le_bytes());
    pkt.extend_from_slice(&0u16.to_le_bytes());
    pkt
}

pub fn build_logoff(message_id: u64, session_id: u64) -> Vec<u8> {
    let mut pkt = build_header(
        CMD_LOGOFF,
        1,
        DEFAULT_CREDITS_REQ,
        message_id,
        0,
        session_id,
    );
    pkt.extend_from_slice(&4u16.to_le_bytes());
    pkt.extend_from_slice(&0u16.to_le_bytes());
    pkt
}

pub fn build_create(
    message_id: u64,
    tree_id: u32,
    session_id: u64,
    rel_path: &str,
    desired_access: u32,
    file_attributes: u32,
    share_access: u32,
    create_disposition: u32,
    create_options: u32,
) -> Vec<u8> {
    let mut pkt = build_header(
        CMD_CREATE,
        1,
        DEFAULT_CREDITS_REQ,
        message_id,
        tree_id,
        session_id,
    );
    let name_bytes = utf16le(rel_path);
    pkt.extend_from_slice(&57u16.to_le_bytes()); // StructureSize
    pkt.push(0); // SecurityFlags
    pkt.push(0); // RequestedOplockLevel
    pkt.extend_from_slice(&2u32.to_le_bytes()); // ImpersonationLevel = Impersonation
    pkt.extend_from_slice(&0u64.to_le_bytes()); // SmbCreateFlags
    pkt.extend_from_slice(&0u64.to_le_bytes()); // Reserved
    pkt.extend_from_slice(&desired_access.to_le_bytes());
    pkt.extend_from_slice(&file_attributes.to_le_bytes());
    pkt.extend_from_slice(&share_access.to_le_bytes());
    pkt.extend_from_slice(&create_disposition.to_le_bytes());
    pkt.extend_from_slice(&create_options.to_le_bytes());
    pkt.extend_from_slice(&120u16.to_le_bytes()); // NameOffset
    pkt.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
    pkt.extend_from_slice(&0u32.to_le_bytes()); // CreateContextsOffset
    pkt.extend_from_slice(&0u32.to_le_bytes()); // CreateContextsLength
    if name_bytes.is_empty() {
        pkt.push(0);
    } else {
        pkt.extend_from_slice(&name_bytes);
    }
    pkt
}

pub fn build_close(message_id: u64, tree_id: u32, session_id: u64, file_id: [u8; 16]) -> Vec<u8> {
    let mut pkt = build_header(
        CMD_CLOSE,
        1,
        DEFAULT_CREDITS_REQ,
        message_id,
        tree_id,
        session_id,
    );
    pkt.extend_from_slice(&24u16.to_le_bytes());
    pkt.extend_from_slice(&0u16.to_le_bytes());
    pkt.extend_from_slice(&0u32.to_le_bytes());
    pkt.extend_from_slice(&file_id);
    pkt
}

pub fn build_query_directory(
    message_id: u64,
    tree_id: u32,
    session_id: u64,
    file_id: [u8; 16],
    flags: u8,
    output_len: u32,
) -> Vec<u8> {
    let mut pkt = build_header(
        CMD_QUERY_DIRECTORY,
        1,
        DEFAULT_CREDITS_REQ,
        message_id,
        tree_id,
        session_id,
    );
    let pattern = utf16le("*");
    pkt.extend_from_slice(&33u16.to_le_bytes());
    pkt.push(0x25); // FileIdBothDirectoryInformation
    pkt.push(flags);
    pkt.extend_from_slice(&0u32.to_le_bytes()); // FileIndex
    pkt.extend_from_slice(&file_id);
    pkt.extend_from_slice(&96u16.to_le_bytes()); // FileNameOffset
    pkt.extend_from_slice(&(pattern.len() as u16).to_le_bytes());
    pkt.extend_from_slice(&output_len.to_le_bytes());
    pkt.extend_from_slice(&pattern);
    pkt
}

pub fn build_read(
    message_id: u64,
    tree_id: u32,
    session_id: u64,
    file_id: [u8; 16],
    offset: u64,
    length: u32,
) -> Vec<u8> {
    let credit_charge = ((length as u64).saturating_sub(1) / 65536 + 1).min(u16::MAX as u64) as u16;
    build_read_with_credits(
        message_id,
        tree_id,
        session_id,
        file_id,
        offset,
        length,
        credit_charge.max(DEFAULT_CREDITS_REQ),
    )
}

pub fn build_read_with_credits(
    message_id: u64,
    tree_id: u32,
    session_id: u64,
    file_id: [u8; 16],
    offset: u64,
    length: u32,
    credits_req: u16,
) -> Vec<u8> {
    let credit_charge = ((length as u64).saturating_sub(1) / 65536 + 1).min(u16::MAX as u64) as u16;
    let mut pkt = build_header(
        CMD_READ,
        credit_charge,
        credits_req.max(credit_charge),
        message_id,
        tree_id,
        session_id,
    );
    pkt.extend_from_slice(&49u16.to_le_bytes());
    pkt.push(0x50); // Padding
    pkt.push(0); // Flags
    pkt.extend_from_slice(&length.to_le_bytes());
    pkt.extend_from_slice(&offset.to_le_bytes());
    pkt.extend_from_slice(&file_id);
    pkt.extend_from_slice(&0u32.to_le_bytes()); // MinimumCount
    pkt.extend_from_slice(&0u32.to_le_bytes()); // Channel
    pkt.extend_from_slice(&0u32.to_le_bytes()); // RemainingBytes
    pkt.extend_from_slice(&0u16.to_le_bytes()); // ReadChannelInfoOffset
    pkt.extend_from_slice(&0u16.to_le_bytes()); // ReadChannelInfoLength
    pkt.push(0); // Buffer[1]
    pkt
}

pub fn build_write(
    message_id: u64,
    tree_id: u32,
    session_id: u64,
    file_id: [u8; 16],
    offset: u64,
    data: &[u8],
) -> Vec<u8> {
    let credit_charge =
        ((data.len() as u64).saturating_sub(1) / 65536 + 1).min(u16::MAX as u64) as u16;
    build_write_with_credits(
        message_id,
        tree_id,
        session_id,
        file_id,
        offset,
        data,
        credit_charge.max(DEFAULT_CREDITS_REQ),
    )
}

pub fn build_write_with_credits(
    message_id: u64,
    tree_id: u32,
    session_id: u64,
    file_id: [u8; 16],
    offset: u64,
    data: &[u8],
    credits_req: u16,
) -> Vec<u8> {
    let credit_charge =
        ((data.len() as u64).saturating_sub(1) / 65536 + 1).min(u16::MAX as u64) as u16;
    let mut pkt = build_header(
        CMD_WRITE,
        credit_charge,
        credits_req.max(credit_charge),
        message_id,
        tree_id,
        session_id,
    );
    pkt.extend_from_slice(&49u16.to_le_bytes());
    pkt.extend_from_slice(&112u16.to_le_bytes()); // DataOffset = 64 + 48
    pkt.extend_from_slice(&(data.len() as u32).to_le_bytes());
    pkt.extend_from_slice(&offset.to_le_bytes());
    pkt.extend_from_slice(&file_id);
    pkt.extend_from_slice(&0u32.to_le_bytes()); // Channel
    pkt.extend_from_slice(&0u32.to_le_bytes()); // RemainingBytes
    pkt.extend_from_slice(&0u16.to_le_bytes()); // WriteChannelInfoOffset
    pkt.extend_from_slice(&0u16.to_le_bytes()); // WriteChannelInfoLength
    pkt.extend_from_slice(&0u32.to_le_bytes()); // Flags
    pkt.extend_from_slice(data);
    pkt
}

pub fn build_set_info_disposition(
    message_id: u64,
    tree_id: u32,
    session_id: u64,
    file_id: [u8; 16],
    delete_pending: bool,
) -> Vec<u8> {
    build_set_info(
        message_id,
        tree_id,
        session_id,
        file_id,
        0x0D, // FileDispositionInformation
        &[u8::from(delete_pending)],
    )
}

pub fn build_set_info_rename(
    message_id: u64,
    tree_id: u32,
    session_id: u64,
    file_id: [u8; 16],
    new_rel_path: &str,
) -> Vec<u8> {
    build_set_info_rename_replace(
        message_id,
        tree_id,
        session_id,
        file_id,
        new_rel_path,
        false,
    )
}

pub fn build_set_info_rename_replace(
    message_id: u64,
    tree_id: u32,
    session_id: u64,
    file_id: [u8; 16],
    new_rel_path: &str,
    replace_if_exists: bool,
) -> Vec<u8> {
    let name_bytes = utf16le(new_rel_path);
    let mut info = Vec::with_capacity(20 + name_bytes.len());
    info.push(u8::from(replace_if_exists));
    info.extend_from_slice(&[0u8; 7]); // Reserved
    info.extend_from_slice(&0u64.to_le_bytes()); // RootDirectory
    info.extend_from_slice(&(name_bytes.len() as u32).to_le_bytes());
    info.extend_from_slice(&name_bytes);
    build_set_info(
        message_id, tree_id, session_id, file_id, 0x0A, // FileRenameInformation
        &info,
    )
}

pub fn build_set_info_basic_mtime(
    message_id: u64,
    tree_id: u32,
    session_id: u64,
    file_id: [u8; 16],
    mtime_ms: i64,
) -> Vec<u8> {
    let mut info = [0u8; 40];
    let ft = unix_ms_to_filetime(mtime_ms);
    info[16..24].copy_from_slice(&ft.to_le_bytes()); // LastWriteTime
    build_set_info(
        message_id, tree_id, session_id, file_id, 0x04, // FileBasicInformation
        &info,
    )
}

pub fn build_set_info_eof(
    message_id: u64,
    tree_id: u32,
    session_id: u64,
    file_id: [u8; 16],
    end_of_file: u64,
) -> Vec<u8> {
    let info = (end_of_file.min(i64::MAX as u64) as i64).to_le_bytes();
    build_set_info(
        message_id, tree_id, session_id, file_id, 0x14, // FileEndOfFileInformation
        &info,
    )
}

fn build_set_info(
    message_id: u64,
    tree_id: u32,
    session_id: u64,
    file_id: [u8; 16],
    file_info_class: u8,
    buffer: &[u8],
) -> Vec<u8> {
    let mut pkt = build_header(
        CMD_SET_INFO,
        1,
        DEFAULT_CREDITS_REQ,
        message_id,
        tree_id,
        session_id,
    );
    pkt.extend_from_slice(&33u16.to_le_bytes());
    pkt.push(0x01); // SMB2_0_INFO_FILE
    pkt.push(file_info_class);
    pkt.extend_from_slice(&(buffer.len() as u32).to_le_bytes());
    pkt.extend_from_slice(&96u16.to_le_bytes()); // BufferOffset
    pkt.extend_from_slice(&0u16.to_le_bytes()); // Reserved
    pkt.extend_from_slice(&0u32.to_le_bytes()); // AdditionalInformation
    pkt.extend_from_slice(&file_id);
    pkt.extend_from_slice(buffer);
    pkt
}

pub fn filetime_to_unix_ms(ft: u64) -> i64 {
    if ft <= 116_444_736_000_000_000 {
        return 0;
    }
    ((ft - 116_444_736_000_000_000) / 10_000) as i64
}

pub fn unix_ms_to_filetime(ms: i64) -> u64 {
    if ms <= 0 {
        return 0;
    }
    (ms as u64)
        .saturating_add(11_644_473_600_000)
        .saturating_mul(10_000)
}
