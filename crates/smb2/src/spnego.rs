use anyhow::{Context, Result};

// OID 1.3.6.1.5.5.2 (SPNEGO)
const SPNEGO_OID: &[u8] = &[0x06, 0x06, 0x2b, 0x06, 0x01, 0x05, 0x05, 0x02];
// OID 1.3.6.1.4.1.311.2.2.10 (NTLMSSP)
const NTLMSSP_OID: &[u8] = &[
    0x06, 0x0a, 0x2b, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x02, 0x02, 0x0a,
];

fn der_len(len: usize) -> Vec<u8> {
    if len < 0x80 {
        vec![len as u8]
    } else if len <= 0xff {
        vec![0x81, len as u8]
    } else {
        vec![0x82, (len >> 8) as u8, len as u8]
    }
}

fn der_tlv(tag: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(1 + 3 + payload.len());
    out.push(tag);
    out.extend_from_slice(&der_len(payload.len()));
    out.extend_from_slice(payload);
    out
}

pub fn wrap_neg_token_init(ntlm_type1: &[u8]) -> Vec<u8> {
    let mech_types = der_tlv(0xa0, &der_tlv(0x30, NTLMSSP_OID));
    let mech_token = der_tlv(0xa2, &der_tlv(0x04, ntlm_type1));
    let mut inner = Vec::with_capacity(mech_types.len() + mech_token.len());
    inner.extend_from_slice(&mech_types);
    inner.extend_from_slice(&mech_token);
    let neg_init = der_tlv(0xa0, &der_tlv(0x30, &inner));
    let mut app_body = Vec::with_capacity(SPNEGO_OID.len() + neg_init.len());
    app_body.extend_from_slice(SPNEGO_OID);
    app_body.extend_from_slice(&neg_init);
    der_tlv(0x60, &app_body)
}

pub fn wrap_neg_token_resp(ntlm_type3: &[u8]) -> Vec<u8> {
    let resp_token = der_tlv(0xa2, &der_tlv(0x04, ntlm_type3));
    der_tlv(0xa1, &der_tlv(0x30, &resp_token))
}

pub fn extract_ntlm_payload(security_buffer: &[u8]) -> Result<&[u8]> {
    let pos = security_buffer
        .windows(8)
        .position(|w| w == b"NTLMSSP\0")
        .context("服务器响应中未找到 NTLMSSP 令牌")?;
    Ok(&security_buffer[pos..])
}
