use dj_devtools_engine::{hash_reader, run};
use std::io::{self, Read};

const EXPECTED: [(&str, &str, &str); 4] = [
    ("md5", "MD5", "900150983cd24fb0d6963f7d28e17f72"),
    ("sha1", "SHA-1", "a9993e364706816aba3e25717850c26c9cd0d89d"),
    ("sha256", "SHA-256", "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"),
    ("sha512", "SHA-512", "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"),
];

#[test]
fn digests_match_known_text_vectors_and_empty_files() {
    let all = run("hash-all", "abc", "", None).unwrap();
    assert_eq!(all.lines().count(), EXPECTED.len());
    for (action, label, digest) in EXPECTED {
        assert!(all
            .lines()
            .any(|line| line.starts_with(label) && line.ends_with(digest)));
        assert_eq!(run(action, "abc", "lower", None).unwrap(), digest);
        assert_eq!(
            run(action, "ignored", "upper", Some(b"abc")).unwrap(),
            digest.to_uppercase()
        );
        assert_eq!(hash_reader(action, &b"abc"[..]).unwrap(), digest);
    }
    assert_eq!(
        run("md5", "ignored", "", Some(&[])).unwrap(),
        "d41d8cd98f00b204e9800998ecf8427e"
    );
    assert!(run("sha1", "abc", "bad", None).is_err());
}

#[test]
fn streaming_larger_than_a_text_frame_hashes_every_chunk() {
    let bytes = io::repeat(b'a').take(1_000_000);
    let digest = hash_reader("sha256", bytes).unwrap();
    assert_eq!(
        digest,
        "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
    );
    let bytes = [0xff, 0, 0x80, 10, 13];
    assert_eq!(
        hash_reader("hash-all", &bytes[..]).unwrap(),
        run("hash-all", "", "", Some(&bytes)).unwrap()
    );
}

#[test]
fn streaming_reader_error_never_returns_partial_hash_or_private_message() {
    struct Broken;
    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("secret"))
        }
    }
    let err = hash_reader("sha256", (&b"abc"[..]).chain(Broken)).unwrap_err();
    assert!(err.contains("读取") && !err.contains("secret"));
    assert!(hash_reader("hmac-sha256", io::empty()).is_err());
}

#[test]
fn hmac_known_vectors_case_and_verbatim_key() {
    let message = "The quick brown fox jumps over the lazy dog";
    for (id, digest) in [
        ("hmac-sha1", "de7c9b85b8b78aa6bc8a7a36f70a90701c9db4d9"),
        ("hmac-sha256", "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8"),
        ("hmac-sha512", "b42af09057bac1e2d41708e48a902e09b5ff7f12ab428a4fe86653c73dd248fb82f948a549f7b791a5b41915ee4d1ec3935357e4e2317250d0372afa2ebeeb3a")
    ] {
        assert_eq!(run(id, message, "key", None).unwrap(), digest);
        assert_eq!(run(&format!("{id}-upper"), message, "key", None).unwrap(), digest.to_uppercase());
        assert_ne!(run(id, message, "key ", None).unwrap(), digest);
        assert!(run(id, message, "", None).unwrap_err().contains("密钥"));
    }
}

#[test]
fn comparison_ignores_outer_space_and_case_only() {
    assert_eq!(run("checksum", " AbCd ", "aBcD\n", None).unwrap(), "一致");
    assert_eq!(run("checksum", "分 开", "分开", None).unwrap(), "不一致");
    assert!(run("checksum", "", "", None).is_err());
}
