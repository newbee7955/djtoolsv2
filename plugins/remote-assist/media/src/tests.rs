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
        // A gap now waits in the bounded reorder window so NACK can fill it,
        // without ever emitting a truncated frame.
        assert!(rx
            .push(packets.len() as u16, 15, true, &packets[2])?
            .is_none());
        assert!(rx.expire(Duration::ZERO));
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
        assert!(rx.push(3, 42, false, p[2])?.is_none());
        assert!(rx.push(4, 42, true, p[3])?.is_none(), "{codec:?}");
        assert!(rx.expire(Duration::ZERO));
    }
    Ok(())
}

#[test]
fn whole_frame_recovers_after_loss() -> Result<()> {
    for codec in [Codec::Avc, Codec::Hevc] {
        let p = recovery_packets(codec);
        let expected: Vec<_> = p
            .iter()
            .flat_map(|n| [0, 0, 0, 1].into_iter().chain(n.iter().copied()))
            .collect();
        assert_eq!(inspect(codec, &expected)?, Some((16, 16)));
        for order in [&[1, 2, 3][..], &[0, 2, 3], &[0, 1, 3], &[0, 1, 2]] {
            let mut rx = Assembler::new(codec);
            rx.push(0, u32::MAX - 2, true, p[3])?;
            for &i in order {
                assert!(
                    rx.push(i as u16 + 1, u32::MAX, i == 3, p[i])?.is_none(),
                    "partial {codec:?} frame after {order:?}"
                );
            }
            assert!(rx.expire(Duration::ZERO), "incomplete frame must expire");
            let mut ready = None;
            for (i, part) in p.iter().enumerate() {
                ready = rx.push(i as u16 + 5, 15, i == 3, part)?;
            }
            assert_eq!(ready.as_ref(), Some(&expected), "{codec:?} {order:?}");
            assert!(rx.push(4, u32::MAX, true, p[3])?.is_none());
        }
    }
    Ok(())
}

#[test]
fn in_frame_reordering_and_wrap_complete_without_pli() -> Result<()> {
    for codec in [Codec::Avc, Codec::Hevc] {
        let p = recovery_packets(codec);
        let expected: Vec<_> = p
            .iter()
            .flat_map(|n| [0, 0, 0, 1].into_iter().chain(n.iter().copied()))
            .collect();
        let mut rx = Assembler::new(codec);
        assert!(rx.push(u16::MAX - 2, 100, true, p[3])?.is_some());
        let seqs = [u16::MAX - 1, u16::MAX, 0, 1];
        let mut ready = None;
        for idx in [0, 2, 1, 3] {
            ready = rx.push(seqs[idx], 101, idx == 3, p[idx])?;
        }
        assert_eq!(ready.as_ref(), Some(&expected), "{codec:?} reordered");
        assert!(rx.drain_ready()?.is_none());

        // NACK fills a gap in frame 102 after frame 103 has already arrived.
        let mut rx = Assembler::new(codec);
        assert!(rx.push(10, 102, false, p[0])?.is_none());
        assert!(rx.push(12, 102, false, p[2])?.is_none());
        assert!(rx.push(13, 102, true, p[3])?.is_none());
        assert!(rx.push(14, 103, false, p[0])?.is_none());
        assert!(rx.push(15, 103, false, p[1])?.is_none());
        assert!(rx.push(16, 103, false, p[2])?.is_none());
        assert!(rx.push(17, 103, true, p[3])?.is_none());
        assert_eq!(rx.push(11, 102, false, p[1])?.as_ref(), Some(&expected));
        assert_eq!(rx.drain_ready()?.as_ref(), Some(&expected));
    }
    Ok(())
}

#[test]
fn cached_parameter_sets_repair_keyframe_and_detect_pictures() {
    for codec in [Codec::Avc, Codec::Hevc] {
        let p = recovery_packets(codec);
        let full: Vec<_> = p
            .iter()
            .flat_map(|n| [0, 0, 0, 1].into_iter().chain(n.iter().copied()))
            .collect();
        let headers = parameter_sets(codec, &full).expect("parameter sets");
        assert!(has_picture(codec, &full));
        assert!(!has_picture(codec, &headers));
        let mut bare_idr = vec![0, 0, 0, 1];
        bare_idr.extend_from_slice(p[3]);
        assert!(keyframe(codec, &bare_idr));
        assert!(!recovery_frame(codec, &bare_idr));
        let repaired = attach_headers(codec, &headers, &bare_idr);
        assert!(recovery_frame(codec, &repaired));
        // Duplicate/partial parameter sets in the input are stripped before attaching.
        let mut partial = vec![0, 0, 0, 1];
        partial.extend_from_slice(p[2]);
        partial.extend_from_slice(&bare_idr);
        let repaired2 = attach_headers(codec, &headers, &partial);
        assert!(recovery_frame(codec, &repaired2));
    }
}

#[test]
fn avc_high_profile_with_scaling_matrix_parses() -> Result<()> {
    // High profile (100), chroma_format_idc=1, 8-bit, scaling matrix present with
    // all 8 lists marked absent (0), 16x16 progressive frame.
    let bits: &[u8] = &[
        100, 0x00,
        0x1f, // profile, constraints, level
             // Bit stream constructed below via helper bytes is verbose; test via Bits directly.
    ];
    let _ = bits;
    let mut sps = vec![0x67, 100, 0x00, 0x1f];
    // Encode RBSP payload using a tiny bit writer:
    // sps_id=0 (1), chroma=1 (010), bit_depth_luma=0 (1), bit_depth_chroma=0 (1),
    // qpprime=0 (0), scaling_matrix_present=1 (1), 8x scaling_list_present=0 (00000000),
    // log2_max_frame_num_minus4=0 (1), pic_order_cnt_type=2 (011), max_num_ref_frames=1 (010),
    // gaps_in_frame_num_value_allowed=0 (0), pic_width_in_mbs_minus1=0 (1),
    // pic_height_in_map_units_minus1=0 (1), frame_mbs_only=1 (1), direct_8x8=1 (1),
    // frame_cropping=0 (0), vui=0 (0), rbsp_stop=1
    let mut writer = 0u64;
    let mut len = 0usize;
    let mut push = |val: u64, n: usize| {
        writer = (writer << n) | val;
        len += n;
    };
    push(0b1, 1); // sps_id = 0
    push(0b010, 3); // chroma_format_idc = 1
    push(0b1, 1); // bit_depth_luma_minus8 = 0
    push(0b1, 1); // bit_depth_chroma_minus8 = 0
    push(0b0, 1); // qpprime_y_zero_transform_bypass_flag = 0
    push(0b1, 1); // seq_scaling_matrix_present_flag = 1
    push(0b0000_0000, 8); // 8 lists absent
    push(0b1, 1); // log2_max_frame_num_minus4 = 0
    push(0b011, 3); // pic_order_cnt_type = 2
    push(0b010, 3); // max_num_ref_frames = 1
    push(0b0, 1); // gaps_in_frame_num_value_allowed_flag = 0
    push(0b1, 1); // pic_width_in_mbs_minus1 = 0 => 16
    push(0b1, 1); // pic_height_in_map_units_minus1 = 0 => 16
    push(0b1, 1); // frame_mbs_only_flag = 1
    push(0b1, 1); // direct_8x8_inference_flag = 1
    push(0b0, 1); // frame_cropping_flag = 0
    push(0b0, 1); // vui_parameters_present_flag = 0
    push(0b1, 1); // stop bit
    let rem = (8 - (len % 8)) % 8;
    writer <<= rem;
    len += rem;
    let total_bytes = len / 8;
    for i in (0..total_bytes).rev() {
        sps.push((writer >> (i * 8)) as u8);
    }
    let mut annex = vec![0, 0, 0, 1];
    annex.extend_from_slice(&sps);
    assert_eq!(inspect(Codec::Avc, &annex)?, Some((16, 16)));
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
