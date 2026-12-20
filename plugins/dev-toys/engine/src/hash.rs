use crate::Output;
use hmac::{
    digest::{DynDigest, KeyInit},
    Hmac, Mac,
};
use md5::Md5;
use sha1::Sha1;
use sha2::{Sha256, Sha512};
use std::io::Read;

const MAX_STREAM: usize = 1024 * 1024 * 1024;

/// Compute one digest or all four in one pass, without taking a file path.
/// The host may close the stream on cancellation. A read error fails the whole job.
pub fn hash_reader(action: &str, reader: impl Read) -> Output {
    hashes(action, reader, false)
}

pub(crate) fn hash_bytes(action: &str, data: &[u8], case: &str) -> Output {
    let upper = match case.trim().to_ascii_lowercase().as_str() {
        "" | "lower" => false,
        "upper" => true,
        _ => return Err("哈希大小写选项应为 lower 或 upper".into()),
    };
    hashes(action, data, upper)
}

fn hashes(action: &str, mut reader: impl Read, upper: bool) -> Output {
    let mut algorithms: Vec<(&str, Box<dyn DynDigest>)> = Vec::with_capacity(4);
    let all = action == "hash-all";
    if all || action == "md5" {
        algorithms.push(("MD5", Box::<Md5>::default()));
    }
    if all || action == "sha1" {
        algorithms.push(("SHA-1", Box::<Sha1>::default()));
    }
    if all || action == "sha256" {
        algorithms.push(("SHA-256", Box::<Sha256>::default()));
    }
    if all || action == "sha512" {
        algorithms.push(("SHA-512", Box::<Sha512>::default()));
    }
    if algorithms.is_empty() {
        return Err("请选择 MD5、SHA-1、SHA-256、SHA-512 或全部哈希".into());
    }

    let mut chunk = [0; 32 * 1024];
    let mut total = 0;
    loop {
        let n = reader
            .read(&mut chunk)
            .map_err(|_| "读取文件失败，未生成哈希")?;
        if n == 0 {
            break;
        }
        total += n;
        if total > MAX_STREAM {
            return Err("文件不能超过 1 GiB".into());
        }
        for (_, digest) in &mut algorithms {
            digest.update(&chunk[..n]);
        }
    }

    let mut lines = Vec::with_capacity(algorithms.len());
    for (name, digest) in algorithms {
        let mut encoded = hex::encode(digest.finalize());
        if upper {
            encoded.make_ascii_uppercase();
        }
        lines.push(if all {
            format!("{name}  {encoded}")
        } else {
            encoded
        });
    }
    Ok(lines.join("\n"))
}

fn sign<M: Mac + KeyInit>(data: &[u8], key: &str) -> Output {
    let mut mac = <M as Mac>::new_from_slice(key.as_bytes()).map_err(|_| "无法初始化 HMAC 密钥")?;
    mac.update(data);
    Ok(hex::encode(mac.finalize().into_bytes()))
}

pub(crate) fn authenticate(action: &str, data: &[u8], key: &str) -> Output {
    if key.is_empty() {
        return Err("请输入 HMAC 密钥".into());
    }
    let algo = action.strip_suffix("-upper").unwrap_or(action);
    let mut text = match algo {
        "hmac-sha1" => sign::<Hmac<Sha1>>(data, key),
        "hmac-sha256" => sign::<Hmac<Sha256>>(data, key),
        "hmac-sha512" => sign::<Hmac<Sha512>>(data, key),
        _ => return Err("不支持的 HMAC 算法".into()),
    }?;
    if action != algo {
        text.make_ascii_uppercase();
    }
    Ok(text)
}

pub(crate) fn compare(input: &str, extra: &str) -> Output {
    if input.trim().is_empty() || extra.trim().is_empty() {
        return Err("请输入两个待比对的值".into());
    }
    let equal = input.trim().to_lowercase() == extra.trim().to_lowercase();
    Ok(if equal { "一致" } else { "不一致" }.into())
}
