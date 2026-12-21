use super::*;
use dj_studio::album::{Op as AlbumOp, S3ProfileDraft, S3Provider};
use dj_time_album::mock_s3::{MockS3Server, MockS3State};
use image::{DynamicImage, ImageBuffer, Rgb};
use std::collections::BTreeMap;

pub fn check(dir: &Path, key: VerifyingKey) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("test-profile");
    std::fs::create_dir_all(&root)?;
    Studio::prepare(&root, &dir.join("bundled"), &key)?;
    let mut s = Studio::new(&root, "acceptance", &dir.join("bundled"), key)?;

    // Offline start probe must succeed cleanly with zero sources.
    let Update::Ready { .. } = s.apply(Op::Start)? else {
        bail!("time-album Start missing Ready")
    };

    // Prepare sample local photo folder
    let photos_dir = temp.path().join("sample-album");
    std::fs::create_dir_all(&photos_dir)?;
    let mut img: ImageBuffer<Rgb<u8>, Vec<u8>> = ImageBuffer::new(96, 96);
    for (x, y, p) in img.enumerate_pixels_mut() {
        *p = Rgb([(x % 200) as u8, (y % 180) as u8, 220]);
    }
    DynamicImage::ImageRgb8(img.clone()).save(photos_dir.join("sky_1.png"))?;
    DynamicImage::ImageRgb8(img).save(photos_dir.join("sky_2.png"))?;

    let Update::Album(view) = s.apply(Op::Album(Box::new(AlbumOp::AddLocalSource(
        photos_dir.to_string_lossy().into_owned(),
    ))))?
    else {
        bail!("missing Album AddLocalSource view")
    };
    ensure!(view.sources.len() == 1);
    let view = wait_album_scan(&mut s)?;
    ensure!(view.total_photos == 2);

    // Mock S3 connection + object scan + ListAllMyBuckets 403 fallback
    let mut jpeg_bytes = Vec::new();
    DynamicImage::ImageRgb8(ImageBuffer::from_pixel(64, 64, Rgb([210, 50, 50]))).write_to(
        &mut std::io::Cursor::new(&mut jpeg_bytes),
        image::ImageFormat::Jpeg,
    )?;
    let mut objects = BTreeMap::new();
    objects.insert(("family-photos".into(), "2025/red.jpg".into()), jpeg_bytes);
    let srv = MockS3Server::start(MockS3State {
        deny_list_buckets: true,
        buckets: vec!["family-photos".into()],
        objects,
        last_auth_header: None,
    })?;

    let draft = S3ProfileDraft {
        id: None,
        name: "测试对象存储".into(),
        provider: S3Provider::Minio,
        endpoint: srv.endpoint.clone(),
        region: "us-east-1".into(),
        bucket: "family-photos".into(),
        prefix: "2025/".into(),
        access_key: Some("AKTEST123".into()),
        secret_key: Some("SKTEST456".into()),
        path_style: true,
    };
    let Update::Album(v2) = s.apply(Op::Album(Box::new(AlbumOp::SaveS3Profile(draft.clone()))))?
    else {
        bail!("missing SaveS3Profile view")
    };
    ensure!(v2.s3_profiles.len() == 1);
    let s3_id = v2.s3_profiles[0].id.clone();

    let Update::Album(_) = s.apply(Op::Album(Box::new(AlbumOp::ConnectS3Source(s3_id))))? else {
        bail!("missing ConnectS3Source view")
    };
    let v3 = wait_album_scan(&mut s)?;
    ensure!(v3.total_photos == 1);

    // Ensure AI consent disabled rejects remote AI analyze cleanly
    ensure!(s
        .apply(Op::Album(Box::new(AlbumOp::AnalyzePhotoWithAi {
            photo_id: v3.sections[0].photos[0].id,
            selection: None,
            question: None,
        })))
        .is_err());

    Ok(())
}

fn wait_album_scan(s: &mut Studio) -> Result<dj_studio::album::View> {
    let start = std::time::Instant::now();
    loop {
        let Update::Album(v) = s.apply(Op::Album(Box::new(AlbumOp::Refresh)))? else {
            bail!("missing Album Refresh view")
        };
        if !v.job.as_ref().is_some_and(|j| j.running) {
            return Ok(*v);
        }
        ensure!(
            start.elapsed() < std::time::Duration::from_secs(15),
            "album background scan timed out"
        );
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
}
