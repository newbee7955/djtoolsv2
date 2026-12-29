use aes::cipher::{BlockEncrypt, KeyInit};
use aes::Aes128;
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256, Sha512};

type HmacSha256 = Hmac<Sha256>;

pub fn sign_smb2_packet(session_key: &[u8; 16], packet: &mut [u8]) {
    if packet.len() < 64 {
        return;
    }
    let flags = u32::from_le_bytes(packet[16..20].try_into().unwrap()) | 0x0000_0008;
    packet[16..20].copy_from_slice(&flags.to_le_bytes());
    packet[48..64].fill(0);
    let mut mac = <HmacSha256 as Mac>::new_from_slice(session_key).expect("HMAC key");
    mac.update(packet);
    let tag = mac.finalize().into_bytes();
    packet[48..64].copy_from_slice(&tag[..16]);
}

pub fn derive_smb3_signing_key(session_key: &[u8; 16]) -> [u8; 16] {
    // MS-SMB2 3.1.4.2 KDF_CounterMode(Ki=SessionKey, Label="SMB2AESCMAC\0", Context="SmbSign\0", L=128)
    let mut mac = <HmacSha256 as Mac>::new_from_slice(session_key).expect("HMAC key");
    mac.update(&1u32.to_be_bytes());
    mac.update(b"SMB2AESCMAC\0");
    mac.update(&[0u8]);
    mac.update(b"SmbSign\0");
    mac.update(&128u32.to_be_bytes());
    let digest = mac.finalize().into_bytes();
    let mut key = [0u8; 16];
    key.copy_from_slice(&digest[..16]);
    key
}

pub fn update_preauth_hash(prev: &[u8; 64], msg: &[u8]) -> [u8; 64] {
    let mut h = Sha512::new();
    h.update(prev);
    h.update(msg);
    h.finalize().into()
}

pub fn derive_smb311_signing_key(session_key: &[u8; 16], preauth_hash: &[u8; 64]) -> [u8; 16] {
    // MS-SMB2 3.1.4.2 KDF_CounterMode(Ki=SessionKey, Label="SMBSigningKey\0", Context=PreauthIntegrityHashValue, L=128)
    let mut mac = <HmacSha256 as Mac>::new_from_slice(session_key).expect("HMAC key");
    mac.update(&1u32.to_be_bytes());
    mac.update(b"SMBSigningKey\0");
    mac.update(&[0u8]);
    mac.update(preauth_hash);
    mac.update(&128u32.to_be_bytes());
    let digest = mac.finalize().into_bytes();
    let mut key = [0u8; 16];
    key.copy_from_slice(&digest[..16]);
    key
}

fn left_shift_one(block: &[u8; 16]) -> [u8; 16] {
    let mut out = [0u8; 16];
    let mut carry = 0u8;
    for i in (0..16).rev() {
        out[i] = (block[i] << 1) | carry;
        carry = block[i] >> 7;
    }
    out
}

pub fn aes_128_cmac(key: &[u8; 16], msg: &[u8]) -> [u8; 16] {
    let cipher = Aes128::new_from_slice(key).expect("AES-128 key");
    let mut l = aes::Block::default();
    cipher.encrypt_block(&mut l);
    let l_bytes: [u8; 16] = l.into();

    let mut k1 = left_shift_one(&l_bytes);
    if l_bytes[0] & 0x80 != 0 {
        k1[15] ^= 0x87;
    }
    let mut k2 = left_shift_one(&k1);
    if k1[0] & 0x80 != 0 {
        k2[15] ^= 0x87;
    }

    let n = if msg.is_empty() {
        1
    } else {
        msg.len().div_ceil(16)
    };
    let complete = !msg.is_empty() && msg.len() % 16 == 0;

    let mut x = [0u8; 16];
    for idx in 0..n {
        let start = idx * 16;
        let mut block = [0u8; 16];
        if idx < n - 1 {
            block.copy_from_slice(&msg[start..start + 16]);
        } else if complete {
            block.copy_from_slice(&msg[start..start + 16]);
            for i in 0..16 {
                block[i] ^= k1[i];
            }
        } else {
            let rem = msg.len() - start;
            if rem > 0 {
                block[..rem].copy_from_slice(&msg[start..]);
            }
            block[rem] = 0x80;
            for i in 0..16 {
                block[i] ^= k2[i];
            }
        }
        for i in 0..16 {
            block[i] ^= x[i];
        }
        let mut blk = aes::Block::from(block);
        cipher.encrypt_block(&mut blk);
        x = blk.into();
    }
    x
}

pub fn sign_smb3_packet(signing_key: &[u8; 16], packet: &mut [u8]) {
    if packet.len() < 64 {
        return;
    }
    let flags = u32::from_le_bytes(packet[16..20].try_into().unwrap()) | 0x0000_0008;
    packet[16..20].copy_from_slice(&flags.to_le_bytes());
    packet[48..64].fill(0);
    let sig = aes_128_cmac(signing_key, packet);
    packet[48..64].copy_from_slice(&sig);
}

pub fn verify_smb3_signature(signing_key: &[u8; 16], packet: &[u8]) -> bool {
    if packet.len() < 64 {
        return false;
    }
    let mut copy = packet.to_vec();
    copy[48..64].fill(0);
    let expected = aes_128_cmac(signing_key, &copy);
    expected == packet[48..64]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nist_sp800_38b_aes128_cmac_vectors() {
        let key: [u8; 16] = [
            0x2b, 0x7e, 0x15, 0x16, 0x28, 0xae, 0xd2, 0xa6, 0xab, 0xf7, 0x15, 0x88, 0x09, 0xcf,
            0x4f, 0x3c,
        ];
        assert_eq!(
            aes_128_cmac(&key, b""),
            [
                0xbb, 0x1d, 0x69, 0x29, 0xe9, 0x59, 0x37, 0x28, 0x7f, 0xa3, 0x7d, 0x12, 0x9b, 0x75,
                0x67, 0x46,
            ]
        );
        let msg16 = [
            0x6b, 0xc1, 0xbe, 0xe2, 0x2e, 0x40, 0x9f, 0x96, 0xe9, 0x3d, 0x7e, 0x11, 0x73, 0x93,
            0x17, 0x2a,
        ];
        assert_eq!(
            aes_128_cmac(&key, &msg16),
            [
                0x07, 0x0a, 0x16, 0xb4, 0x6b, 0x4d, 0x41, 0x44, 0xf7, 0x9b, 0xdd, 0x9d, 0xd0, 0x4a,
                0x28, 0x7c,
            ]
        );
    }

    #[test]
    fn smb311_preauth_hash_and_signing_key_roundtrip() {
        let h1 = update_preauth_hash(&[0u8; 64], b"neg-req");
        let h2 = update_preauth_hash(&h1, b"neg-resp");
        assert_ne!(h1, [0u8; 64]);
        assert_ne!(h2, h1);
        let sk = [0x42u8; 16];
        let k311 = derive_smb311_signing_key(&sk, &h2);
        let k300 = derive_smb3_signing_key(&sk);
        assert_ne!(k311, k300);

        let mut pkt = vec![0u8; 72];
        pkt[0..4].copy_from_slice(&[0xFE, b'S', b'M', b'B']);
        pkt[4..6].copy_from_slice(&64u16.to_le_bytes());
        sign_smb3_packet(&k311, &mut pkt);
        assert!(verify_smb3_signature(&k311, &pkt));
        pkt[70] ^= 0x01;
        assert!(!verify_smb3_signature(&k311, &pkt));
    }
}
