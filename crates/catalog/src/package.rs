use super::*;
use ed25519_dalek::{Signature, Signer, SigningKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{Cursor, Read, Write};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

pub const IMAGE_LIMIT: u64 = 128 << 20;
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
pub fn digest(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}
pub fn read_bounded(path: &Path, max: u64) -> Result<Vec<u8>> {
    let mut data = vec![];
    fs::File::open(path)?.take(max + 1).read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= max, "超出大小限制");
    Ok(data)
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub manifest: Manifest,
    pub archive: String,
    pub digest: String,
    length: u64,
    expires: u64,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Signed {
    pub target: Target,
    signature: String,
}
pub fn pack(
    dir: &Path,
    m: &Manifest,
    image: &[u8],
    key: &SigningKey,
    expires: u64,
) -> Result<PathBuf> {
    validate(m)?;
    ensure!(
        !image.is_empty() && image.len() as u64 <= IMAGE_LIMIT,
        "插件大小无效"
    );
    fs::create_dir_all(dir)?;
    let path = dir.join(format!("{}-{}.djp", m.id, m.version));
    let mut zip = ZipWriter::new(Cursor::new(vec![]));
    let opt = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    zip.start_file("plugin.json", opt)?;
    zip.write_all(&serde_json::to_vec(m)?)?;
    zip.start_file(ENTRY, opt)?;
    zip.write_all(image)?;
    let bytes = zip.finish()?.into_inner();
    let target = Target {
        manifest: m.clone(),
        archive: digest(&bytes),
        digest: digest(image),
        length: bytes.len() as u64,
        expires,
    };
    let signature = hex::encode(key.sign(&serde_json::to_vec(&target)?).to_bytes());
    fs::write(&path, bytes)?;
    fs::write(
        path.with_extension("djp.sig"),
        serde_json::to_vec(&Signed { target, signature })?,
    )?;
    Ok(path)
}
pub fn verify(data: &[u8], key: &VerifyingKey, check_time: bool) -> Result<Signed> {
    let s: Signed = serde_json::from_slice(data)?;
    key.verify_strict(
        &serde_json::to_vec(&s.target)?,
        &Signature::from_slice(&hex::decode(&s.signature)?)?,
    )
    .context("签名无效")?;
    ensure!(
        !check_time || s.target.expires > now(),
        "离线安装签名已过期"
    );
    validate(&s.target.manifest)?;
    ensure!(
        s.target.digest.len() == 64 && s.target.digest.bytes().all(|b| b.is_ascii_hexdigit()),
        "无效摘要"
    );
    Ok(s)
}
pub fn inspect(path: &Path, key: &VerifyingKey) -> Result<Manifest> {
    Ok(open(path, key)?.0.target.manifest)
}
pub fn open(path: &Path, key: &VerifyingKey) -> Result<(Signed, Vec<u8>)> {
    let s = verify(
        &read_bounded(&path.with_extension("djp.sig"), 256 << 10)?,
        key,
        true,
    )?;
    let t = &s.target;
    let bytes = read_bounded(path, IMAGE_LIMIT + (256 << 10))?;
    ensure!(
        bytes.len() as u64 == t.length && digest(&bytes) == t.archive,
        "安装包摘要不一致"
    );
    let mut zip = ZipArchive::new(Cursor::new(bytes))?;
    ensure!(zip.len() == 2, "安装包条目不匹配");
    let mut data = vec![];
    for (i, name, limit) in [(0, "plugin.json", 128 << 10), (1, ENTRY, IMAGE_LIMIT)] {
        let entry = zip.by_index(i)?;
        ensure!(
            entry.name_raw() == name.as_bytes()
                && entry.is_file()
                && !entry.is_symlink()
                && entry.size() <= limit
                && entry.compression() == CompressionMethod::Stored,
            "非法安装包条目"
        );
        data.clear();
        entry.take(limit + 1).read_to_end(&mut data)?;
        ensure!(data.len() as u64 <= limit, "解包超限");
        if i == 0 {
            ensure!(
                serde_json::from_slice::<Manifest>(&data)? == t.manifest,
                "清单不匹配"
            );
        }
    }
    ensure!(digest(&data) == t.digest, "插件摘要无效");
    Ok((s, data))
}
