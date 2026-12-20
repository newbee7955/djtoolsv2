//! Profile files use per-user DPAPI. Portable backups require a separate
//! password and are authenticated before any JSON or paths are accepted.
use anyhow::{ensure, Context, Result};
use ring::{
    aead, pbkdf2,
    rand::{SecureRandom, SystemRandom},
};
use std::{
    io::{Read, Write},
    num::NonZeroU32,
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};
use zeroize::{Zeroize, Zeroizing};

pub const MAX_BYTES: usize = 8 << 20;
const MAGIC: &[u8; 8] = b"DJ2BAK01";
const PURPOSE: &[u8] = b"Doujiao2/native-settings/v1";
fn crypt(input: &[u8], protect: bool) -> Result<Vec<u8>> {
    ensure!(
        !input.is_empty() && input.len() <= MAX_BYTES,
        "配置大小无效"
    );
    let data = CRYPT_INTEGER_BLOB {
        cbData: input.len() as u32,
        pbData: input.as_ptr().cast_mut(),
    };
    let entropy = CRYPT_INTEGER_BLOB {
        cbData: PURPOSE.len() as u32,
        pbData: PURPOSE.as_ptr().cast_mut(),
    };
    let mut out = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    // Input slices remain live throughout this synchronous call. Windows
    // allocates the output and requires LocalFree, including after unprotect.
    unsafe {
        let ok = if protect {
            CryptProtectData(
                &data,
                null(),
                &entropy,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &data,
                null_mut(),
                &entropy,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        ensure!(
            ok != 0 && !out.pbData.is_null(),
            "无法使用当前 Windows 用户解密或保存设置，原文件已保留"
        );
        let buf = std::slice::from_raw_parts_mut(out.pbData, out.cbData as usize);
        let bytes = buf.to_vec();
        buf.zeroize();
        LocalFree(out.pbData.cast());
        Ok(bytes)
    }
}
pub fn load<T: serde::de::DeserializeOwned + Default>(path: &Path) -> Result<T> {
    use std::os::windows::fs::MetadataExt;
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(T::default()),
        Err(e) => return Err(e.into()),
        Ok(m) => ensure!(
            m.is_file() && m.file_attributes() & 0x400 == 0,
            "配置文件路径无效"
        ),
    }
    let mut data = vec![];
    std::fs::File::open(path)?
        .take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut data)?;
    let plain = Zeroizing::new(crypt(&data, false)?);
    serde_json::from_slice(&plain).map_err(|_| anyhow::anyhow!("无法识别配置版本，原文件已保留"))
}
pub fn save<T: serde::Serialize>(path: &Path, value: &T) -> Result<()> {
    let plain = Zeroizing::new(serde_json::to_vec(value)?);
    let data = crypt(&plain, true)?;
    ensure!(data.len() <= MAX_BYTES, "设置过大");
    let dir = path.parent().context("缺少配置目录")?;
    std::fs::create_dir_all(dir)?;
    let mut f = tempfile::NamedTempFile::new_in(dir)?;
    f.write_all(&data)?;
    f.as_file().sync_all()?;
    f.persist(path).map_err(|e| e.error)?;
    Ok(())
}
fn key(password: &str, salt: &[u8]) -> Result<aead::LessSafeKey> {
    ensure!(
        password.trim().chars().count() >= 8 && password.len() <= 1024,
        "备份密码至少需要 8 个字符"
    );
    let mut bytes = Zeroizing::new([0u8; 32]);
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        NonZeroU32::new(600_000).unwrap(),
        salt,
        password.as_bytes(),
        &mut bytes[..],
    );
    let k = aead::UnboundKey::new(&aead::AES_256_GCM, &bytes[..])
        .map_err(|_| anyhow::anyhow!("密钥初始化失败"))?;
    Ok(aead::LessSafeKey::new(k))
}
pub fn seal(password: &str, plain: &[u8]) -> Result<Vec<u8>> {
    ensure!(plain.len() <= MAX_BYTES - 52, "备份过大");
    let mut out = vec![0; 36];
    out[..8].copy_from_slice(MAGIC);
    SystemRandom::new()
        .fill(&mut out[8..])
        .map_err(|_| anyhow::anyhow!("无法生成随机数"))?;
    let mut body = plain.to_vec();
    key(password, &out[8..24])?
        .seal_in_place_append_tag(
            aead::Nonce::assume_unique_for_key(out[24..36].try_into()?),
            aead::Aad::from(&out),
            &mut body,
        )
        .map_err(|_| anyhow::anyhow!("无法加密备份"))?;
    out.extend_from_slice(&body);
    Ok(out)
}
pub fn open(password: &str, packed: &[u8]) -> Result<Vec<u8>> {
    ensure!(
        (52..=MAX_BYTES).contains(&packed.len()) && packed.starts_with(MAGIC),
        "只接受豆角 2.0 加密配置备份"
    );
    let mut body = packed[36..].to_owned();
    let data = key(password, &packed[8..24])?
        .open_in_place(
            aead::Nonce::assume_unique_for_key(packed[24..36].try_into()?),
            aead::Aad::from(&packed[..36]),
            &mut body,
        )
        .map_err(|_| anyhow::anyhow!("密码错误或备份不完整，原配置未变更"))?;
    let len = data.len();
    body.truncate(len);
    Ok(body)
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn protected_file_roundtrip_and_corruption() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let p = dir.path().join("models.dat");
        let value = json!({"key":"NOT-FOR-LOGS-127"});
        save(&p, &value)?;
        save(&p, &value)?;
        assert_eq!(load::<serde_json::Value>(&p)?, value);
        let mut encoded = std::fs::read(&p)?;
        assert!(!String::from_utf8_lossy(&encoded).contains("NOT-FOR-LOGS-127"));
        let end = encoded.len() - 1;
        encoded[end] ^= 1;
        std::fs::write(&p, &encoded)?;
        assert!(load::<serde_json::Value>(&p).is_err());
        assert_eq!(std::fs::read(&p)?, encoded);
        Ok(())
    }
    #[test]
    fn portable_backup_denies_tampering_and_wrong_password() -> anyhow::Result<()> {
        let content = b"fixture-model-key";
        let password = "test-only-pass";
        let mut packed = seal(password, content)?;
        assert!(seal("abc", content).is_err());
        assert!(!String::from_utf8_lossy(&packed).contains("fixture-model-key"));
        assert_eq!(open(password, &packed)?, content);
        assert!(open("wrong-password", &packed).is_err());
        assert!(open(password, &packed[..18]).is_err());
        packed[32] ^= 1;
        assert!(open(password, &packed).is_err());
        Ok(())
    }
}
