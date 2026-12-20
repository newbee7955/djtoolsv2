use super::*;
fn sample() -> RgbaImage {
    RgbaImage::from_fn(96, 72, |x, y| Rgba([x as u8, y as u8, 60, 192]))
}
#[test]
fn paste_bitmap_and_export_without_overwriting() -> Result<()> {
    // The Windows GPUI clipboard adapter reconstructs a BMP file from CF_DIB.
    // Exercise that payload without reading or writing the system clipboard.
    let root = tempfile::tempdir()?;
    let mut service = Service::new(root.path())?;
    let source = sample();
    let mut bmp = Cursor::new(Vec::new());
    source.write_to(&mut bmp, ImageFormat::Bmp)?;
    let view = service.handle(Op::Paste(STANDARD.encode(bmp.into_inner())))?;
    assert_eq!((view.width, view.height), source.dimensions());
    assert_eq!(service.pixels()?, &source);
    service.handle(Op::Draw(mark(Tool::Marker)))?;
    let path = root.path().join("合成图.png");
    let export = Op::Export(path.to_string_lossy().into_owned());
    service.handle(export.clone())?;
    let saved = fs::read(&path)?;
    assert_eq!(decode(&saved)?, *service.pixels()?);
    service.handle(Op::ClearMarks)?;
    assert!(service.handle(export).is_err());
    assert_eq!(fs::read(path)?, saved);
    assert!(service
        .handle(Op::Paste(STANDARD.encode("not an image")))
        .is_err());
    assert_eq!(service.pixels()?, &source);
    Ok(())
}
fn mark(tool: Tool) -> Mark {
    Mark {
        tool,
        points: vec![(50, 40), (8, 5)],
        rgb: 0xff0000,
        size: 12,
        fill: false,
        text: "中文\n第二行".into(),
    }
}
#[test]
fn marks_change_pixels() -> Result<()> {
    use Tool::*;
    for tool in [
        Rect, Oval, Arrow, Line, Pen, Marker, Number, Text, Block, Blur,
    ] {
        let mut img = sample();
        draw::apply(&mut img, &mark(tool), 1)?;
        assert_ne!(img, sample(), "{tool:?}");
        if tool == Marker {
            assert!((192..255).contains(&img.get_pixel(29, 22)[3]))
        }
        if matches!(tool, Rect | Oval) {
            assert_eq!(img.get_pixel(29, 22), sample().get_pixel(29, 22));
            let mut m = mark(tool);
            m.fill = true;
            draw::apply(&mut img, &m, 1)?;
            assert_eq!(img.get_pixel(29, 22)[0], 255)
        }
    }
    Ok(())
}
#[test]
fn transforms_history_and_gallery() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut s = Service::new(root.path())?;
    s.replace(Some(sample()));
    assert_eq!(s.handle(Op::Draw(mark(Tool::Number)))?.next, 2);
    assert_eq!(s.handle(Op::ResetNumber)?.next, 1);
    s.handle(Op::Rotate)?;
    s.handle(Op::Flip)?;
    s.handle(Op::Crop((58, 55), (8, 5)))?;
    assert_eq!(s.pixels()?.dimensions(), (50, 50));
    let composite = s.pixels()?.clone();
    s.handle(Op::ClearMarks)?;
    assert_eq!(s.pixels()?.get_pixel(0, 0), sample().get_pixel(5, 8));
    assert_ne!(*s.pixels()?, composite);
    s.handle(Op::Undo)?;
    assert_eq!(*s.pixels()?, composite);
    s.handle(Op::Redo)?;
    s.handle(Op::Undo)?;
    assert!(s.handle(Op::Paste("invalid".into())).is_err());
    assert_eq!(*s.pixels()?, composite);
    let path = root.path().join("out.jpg");
    s.handle(Op::Export(path.to_string_lossy().into()))?;
    assert_eq!(image::guess_format(&fs::read(path)?)?, ImageFormat::Jpeg);
    s.handle(Op::Save)?;
    let name = s.handle(Op::Gallery(0))?.items[0].0.clone();
    s.handle(Op::Close)?;
    s.handle(Op::Reopen(name.clone()))?;
    assert_eq!(*s.pixels()?, composite);
    assert!(s.handle(Op::Delete("../out.jpg".into())).is_err());
    assert_eq!(s.handle(Op::Delete(name))?.total, 0);
    fs::write(s.dir.join("other.png"), b"keep")?;
    s.handle(Op::Save)?;
    s.handle(Op::Gallery(0))?;
    assert_eq!(s.handle(Op::DeleteAll)?.total, 0);
    assert!(s.dir.join("other.png").exists());
    let v = s.handle(Op::Blank)?;
    assert_eq!((v.width, v.height), (1920, 1080));
    assert!(!v.undo);
    Ok(())
}

#[test]
fn gallery_scrolling_has_stable_batches_and_delete_resets() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut gallery = Service::new(root.path())?;
    let data = png(&sample())?;
    for i in 0..23 {
        fs::write(gallery.dir.join(format!("DJ-{i:013}.png")), &data)?;
    }
    let first = gallery.handle(Op::Gallery(0))?;
    assert_eq!((first.total, first.items.len()), (23, 10));
    let next = gallery.handle(Op::Gallery(10))?;
    assert!(next
        .items
        .iter()
        .all(|(name, thumb)| !thumb.is_empty()
            && !first.items.iter().any(|(other, _)| other == name)));
    assert_eq!(gallery.handle(Op::Gallery(20))?.items.len(), 3);
    assert_eq!(gallery.handle(Op::Gallery(10))?.items, next.items);
    let after = gallery.handle(Op::Delete(next.items[0].0.clone()))?;
    assert_eq!((after.total, after.offset), (22, 0));
    Ok(())
}
