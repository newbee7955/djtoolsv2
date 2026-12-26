use super::*;

#[test]
fn bounds_and_even_dimensions() {
    assert!(valid_size(3840, 2160));
    assert!(valid_size(2160, 3840));
    assert!(!valid_size(3840, 2162));
    assert!(!valid_size(65536, 65536));
    assert!(!valid_size(1919, 1080));
}

#[test]
#[ignore = "requires a hardware MFT and D3D11 decoder, no screen read"]
fn hardware_roundtrip() -> anyhow::Result<()> {
    for codec in [Codec::Avc, Codec::Hevc] {
        let size = (1920, 1080);
        let mut tx = Encoder::from_bgra(codec, size, 60, 8_000_000, &vec![120; 1920 * 1080 * 4])?;
        let mut rx = Decoder::new(codec, size)?;
        let mut frames = 0;
        let mut total = 0;
        let mut keyframes = 0;
        let start = std::time::Instant::now();
        for i in 0..120 {
            if let Some(bytes) = tx.encode(i % 60 == 0)? {
                if i < 3 {
                    println!(
                        "{codec:?} {i} len {} {:02x?}",
                        bytes.len(),
                        &bytes[..32.min(bytes.len())]
                    );
                }
                let key = keyframe(codec, &bytes);
                if key {
                    assert_eq!(inspect(codec, &bytes)?, Some(size));
                    assert!(
                        recovery_frame(codec, &bytes),
                        "incomplete {codec:?} keyframe"
                    );
                }
                keyframes += key as u32;
                total += bytes.len();
                if i == 60 {
                    tx.bitrate(6_000_000)?;
                }
                if let Some(frame) = rx.decode(&bytes, key)? {
                    let mut pixels = vec![0; (size.0 * size.1 * 4) as usize];
                    frame.copy_to(&mut pixels);
                    let mid = pixels.len() / 2 + size.0 as usize * 2;
                    assert!(
                        pixels[mid..mid + 3]
                            .iter()
                            .all(|&v| (114..=126).contains(&v)),
                        "{:?}",
                        &pixels[mid..mid + 4]
                    );
                    frames += 1;
                }
            }
        }
        println!(
            "{codec:?} {size:?} {frames} frames {keyframes} keyframes {total} bytes in {:?}",
            start.elapsed()
        );
        assert!(frames >= 110 && keyframes >= 2);
    }
    Ok(())
}

#[test]
fn packetization_roundtrip_and_loss() -> Result<()> {
    for (codec, header) in [(Codec::Avc, vec![0x65]), (Codec::Hevc, vec![40, 1])] {
        let mut frame = vec![0, 0, 0, 1];
        frame.extend(header);
        frame.extend(vec![145; 3900]);
        let packets = packetize(codec, &frame)?;
        assert!(packets.len() > 2 && packets.iter().all(|p| p.len() <= 1170));
        let mut rx = Assembler::new(codec);
        for (i, p) in packets.iter().enumerate() {
            let ready = rx.push((i as u16).wrapping_sub(2), 12, i + 1 == packets.len(), p)?;
            if i + 1 == packets.len() {
                assert_eq!(ready, Some(frame.clone()));
            } else {
                assert_eq!(ready, None);
            }
        }
        rx.push(packets.len() as u16 - 2, 15, false, &packets[0])?;
        assert!(rx
            .push(packets.len() as u16, 15, true, &packets[2])
            .is_err());
        assert!(rx.push(77, 20, true, &[]).is_err());
        assert!(inspect(codec, &[0, 0, 1, 0x67]).is_err() || codec == Codec::Hevc);
    }
    Ok(())
}

// One RTP packet per NAL. Both samples describe a 16x16 picture.
fn recovery_packets(codec: Codec) -> Vec<&'static [u8]> {
    match codec {
        Codec::Avc => vec![
            &[9, 240],
            &[0x67, 66, 0, 10, 0xf4, 0xf2],
            &[0x68, 0xce, 0x3c, 0x80],
            &[0x65, 0xb8, 0x80],
        ],
        Codec::Hevc => vec![
            &[64, 1, 0x0c, 1, 0xff, 0xff, 1, 0x60],
            &[
                66, 1, 1, 1, 0x60, 0, 0, 3, 0, 0x90, 0, 0, 3, 0, 0, 3, 0, 90, 0xa0, 0x88, 0x45,
                0xc0,
            ],
            &[68, 1, 0xc0, 0xf1, 0x83],
            &[40, 1, 0xaf, 0x80],
        ],
    }
}

#[test]
fn lost_sps_never_emits_the_idr_tail() -> Result<()> {
    for codec in [Codec::Avc, Codec::Hevc] {
        let mut rx = Assembler::new(codec);
        let p = recovery_packets(codec);
        assert!(rx.push(1, 42, false, p[0])?.is_none());
        assert!(rx.push(3, 42, false, p[2]).is_err());
        assert!(rx.push(4, 42, true, p[3])?.is_none(), "{codec:?}");
    }
    Ok(())
}

#[test]
fn whole_frame_recovers_after_loss_and_reordering() -> Result<()> {
    for codec in [Codec::Avc, Codec::Hevc] {
        let p = recovery_packets(codec);
        let expected: Vec<_> = p
            .iter()
            .flat_map(|n| [0, 0, 0, 1].into_iter().chain(n.iter().copied()))
            .collect();
        assert_eq!(inspect(codec, &expected)?, Some((16, 16)));
        for order in [
            &[1, 2, 3][..],
            &[0, 2, 3],
            &[0, 1, 3],
            &[0, 1, 2],
            &[0, 2, 1, 3],
        ] {
            let mut rx = Assembler::new(codec);
            rx.push(0, u32::MAX - 2, true, p[3])?;
            let mut lost = false;
            for &i in order {
                match rx.push(i as u16 + 1, u32::MAX, i == 3, p[i]) {
                    Ok(None) => {}
                    Ok(Some(_)) => panic!("partial {codec:?} frame after {order:?}"),
                    Err(_) => lost = true,
                }
            }
            let mut ready = None;
            for (i, part) in p.iter().enumerate() {
                match rx.push(i as u16 + 5, 15, i == 3, part) {
                    Ok(frame) => ready = frame,
                    Err(_) => lost = true,
                }
            }
            assert!(lost, "receiver must request a keyframe");
            assert_eq!(ready.as_ref(), Some(&expected), "{codec:?} {order:?}");
            assert!(rx.push(4, u32::MAX, true, p[3])?.is_none());
        }
    }
    Ok(())
}

#[test]
fn recovery_requires_valid_parameter_sets_before_the_key_slice() {
    for codec in [Codec::Avc, Codec::Hevc] {
        let p = recovery_packets(codec);
        let assemble = |units: &[&[u8]]| -> Vec<_> {
            units
                .iter()
                .flat_map(|n| [0, 0, 0, 1].into_iter().chain(n.iter().copied()))
                .collect()
        };
        assert!(recovery_frame(codec, &assemble(&p)));
        let mut wrong_id = p.clone();
        wrong_id[2] = match codec {
            Codec::Avc => &[0x68, 0xa0, 0x3c, 0x80],
            Codec::Hevc => &[68, 1, 0xa0, 0xf1, 0x83],
        };
        assert!(!recovery_frame(codec, &assemble(&wrong_id)));
        let mut late_pps = p.clone();
        late_pps.swap(2, 3);
        assert!(!recovery_frame(codec, &assemble(&late_pps)));
        for index in if codec == Codec::Avc { 1..=2 } else { 0..=2 } {
            let mut units = p.clone();
            units.remove(index);
            assert!(
                !recovery_frame(codec, &assemble(&units)),
                "{codec:?} missing {index}"
            );
            let mut units = p.clone();
            units[index] = &units[index][..2];
            assert!(
                !recovery_frame(codec, &assemble(&units)),
                "{codec:?} truncated {index}"
            );
        }
    }
}
