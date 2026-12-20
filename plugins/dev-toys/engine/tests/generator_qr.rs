use base64::{engine::general_purpose::STANDARD, Engine};
use dj_devtools_engine::run;
use quircs::{EccLevel, Quirc};
use std::{collections::HashSet, io::Cursor};

#[test]
fn uuid_v4_and_variant_bits_survive_case_and_hyphen_options() {
    for (count, opts, n) in [
        ("", "", 5),
        ("1", "compact", 1),
        ("50", "upper compact", 50),
        ("4", "upper", 4),
    ] {
        let output = run("uuid", count, opts, None).unwrap();
        let ids: HashSet<_> = output.lines().collect();
        assert_eq!(ids.len(), n);
        for id in ids {
            if opts.contains("compact") {
                assert_eq!(id.len(), 32);
            } else {
                assert_eq!(
                    id.split('-').map(str::len).collect::<Vec<_>>(),
                    [8, 4, 4, 4, 12]
                );
            }
            let digits = id.replace('-', "");
            assert!(digits.bytes().all(|c| c.is_ascii_hexdigit()));
            assert_eq!(&digits[12..13], "4");
            assert!("89abAB".contains(&digits[16..17]));
            assert_eq!(
                digits,
                if opts.contains("upper") {
                    digits.to_uppercase()
                } else {
                    digits.to_lowercase()
                }
            );
        }
    }
    for (count, opts) in [("0", ""), ("51", ""), ("NaN", ""), ("1", "bad")] {
        assert!(run("uuid", count, opts, None).is_err());
    }
}

#[test]
fn default_passwords_guarantee_each_enabled_class_and_remove_ambiguous_characters() {
    let output = run("password", "", "", None).unwrap();
    assert_eq!(output.lines().count(), 5);
    for password in output.lines() {
        assert_eq!(password.len(), 16);
        assert!(password.bytes().any(|c| c.is_ascii_uppercase()));
        assert!(password.bytes().any(|c| c.is_ascii_lowercase()));
        assert!(password.bytes().any(|c| c.is_ascii_digit()));
        assert!(password.bytes().any(|c| c.is_ascii_punctuation()));
        assert!(!password.contains(['O', '0', 'l', 'I', '1']));
    }
}

#[test]
fn password_class_subset_and_length_limits() {
    for (len, flags, alphabet) in [
        ("6", "1-", "23456789"),
        ("48", "a", "abcdefghijklmnopqrstuvwxyz"),
        ("8", "A", "ABCDEFGHIJKLMNOPQRSTUVWXYZ"),
        ("12", "!", "!@#$%^&*()_+-=[]{}|;:,.<>?"),
    ] {
        let result = run("password", len, flags, None).unwrap();
        assert_eq!(result.lines().count(), 5);
        for line in result.lines() {
            assert_eq!(line.len(), len.parse::<usize>().unwrap());
            assert!(line.chars().all(|c| alphabet.contains(c)));
        }
    }
    for (len, flags) in [
        ("5", ""),
        ("49", ""),
        ("nan", ""),
        ("20", "-"),
        ("12", "AaX"),
    ] {
        assert!(run("password", len, flags, None).is_err());
    }
}

#[test]
fn hex_conversion_includes_rgb_and_rounded_hsl() {
    for (hex, expected) in [
        ("#6366f1", "#6366f1\nrgb(99, 102, 241)\nhsl(239, 84%, 67%)"),
        ("ff0000", "#ff0000\nrgb(255, 0, 0)\nhsl(0, 100%, 50%)"),
        ("#FFFFFF", "#ffffff\nrgb(255, 255, 255)\nhsl(0, 0%, 100%)"),
        ("000000", "#000000\nrgb(0, 0, 0)\nhsl(0, 0%, 0%)"),
        ("#00ff00", "#00ff00\nrgb(0, 255, 0)\nhsl(120, 100%, 50%)"),
        ("#0000FF", "#0000ff\nrgb(0, 0, 255)\nhsl(240, 100%, 50%)"),
    ] {
        assert_eq!(run("color", hex, "", None).unwrap(), expected);
    }
    for bad in ["#aaa", "#gg0000", "##ff0000", "文文"] {
        assert!(run("color", bad, "", None).is_err());
    }
}

#[test]
fn pngs_are_scannable_at_all_correction_levels_and_preserve_text() {
    let payload = " 豆角工具箱\nhttps://doujiao.app/🙂 ";
    for (level, width) in [
        (EccLevel::L, 160),
        (EccLevel::M, 240),
        (EccLevel::Q, 320),
        (EccLevel::H, 360),
    ] {
        let opts = format!("{level:?} {width} #173757 #fffaf2");
        let output = run("qr-code", payload, &opts, None).unwrap();
        let png = STANDARD
            .decode(output.strip_prefix("data:image/png;base64,").unwrap())
            .unwrap();
        let mut reader = png::Decoder::new(Cursor::new(png)).read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let frame = reader.next_frame(&mut pixels).unwrap();
        assert_eq!((frame.width, frame.height), (width as u32, width as u32));
        assert_eq!(frame.color_type, png::ColorType::Rgb);
        assert_eq!(&pixels[..3], &[255, 250, 242]);
        let gray = pixels
            .as_chunks::<3>()
            .0
            .iter()
            .map(|&rgb| {
                assert!(rgb == [23, 55, 87] || rgb == [255, 250, 242]);
                rgb[1]
            })
            .collect::<Vec<_>>();
        let mut scanner = Quirc::default();
        let code = scanner
            .identify(width, width, &gray)
            .next()
            .unwrap()
            .unwrap();
        let result = code.decode().unwrap();
        assert_eq!(result.payload, payload.as_bytes());
        assert_eq!(result.ecc_level, level);
        assert_eq!(result.eci, Some(quircs::Eci::Utf8));
    }
}

#[test]
fn impossible_or_oversize_qr_configuration_is_reported() {
    for opts in [
        "X",
        "Q 159",
        "Q 361",
        "M 240 broken",
        "Q 220 #000000 #000000",
        "L 200 #010203 #ffffff extra",
    ] {
        let err = run("qr-code", "test", opts, None).unwrap_err();
        assert!(err.contains("二维码"), "{err}");
    }
    assert!(run("qr-code", "  ", "", None).is_err());
    assert!(run("qr-code", &"a".repeat(10000), "", None).is_err());
}
