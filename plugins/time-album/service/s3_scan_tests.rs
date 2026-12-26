use super::*;
use dj_studio::album::{S3Provider, SourceKind};
use dj_time_album::mock_s3::{MockS3Server, MockS3State};

fn check_scan(pages: &[(u16, &str)], complete: bool) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let db = AlbumDb::open(temp.path())?;
    db.upsert_source("source", SourceKind::S3, "test", "test")?;
    let id = db.upsert_photo_meta(
        "source",
        "a.png",
        "a.png",
        "image",
        42,
        15,
        &Default::default(),
        "",
        None,
        None,
    )?;
    db.add_custom_tag(id, "保留标记")?;
    let server = MockS3Server::start_with_pages(
        MockS3State::default(),
        pages
            .iter()
            .map(|&(code, body)| (code, body.into()))
            .collect(),
    )?;
    let cfg = s3::S3EndpointConfig {
        provider: S3Provider::Minio,
        endpoint: server.endpoint.clone(),
        region: "us-east-1".into(),
        bucket: "sample".into(),
        prefix: String::new(),
        access_key: "demo".into(),
        secret_key: "fixture".into(),
        path_style: true,
    };
    let result = run_scan_s3_job(
        temp.path(),
        "source",
        "test",
        Some(&cfg),
        None,
        1,
        &AtomicU64::new(1),
        &AtomicBool::new(false),
        &AtomicBool::new(false),
        1,
        &Arc::new(AtomicU64::new(1)),
        &Arc::new(Mutex::new(None)),
        &Arc::new(Mutex::new(None)),
    );
    let old = db.photo_detail(id)?;
    let error = &db.list_sources()?[0].last_error;
    if complete {
        result?;
        assert!(old.is_none() && error.is_empty());
    } else {
        assert!(old.is_some(), "lost index after {pages:?}, {result:?}");
        assert_eq!(old.unwrap().card.custom_tags, ["保留标记"]);
        assert!(error.contains("重试"), "{result:?}, {error}");
        assert!(result.is_err(), "{result:?}");
    }
    Ok(())
}

#[test]
fn remote_scan_preserves_index_on_invalid_listings() -> Result<()> {
    for body in [
        "<html>Maintenance</html>",
        "<ListBucketResult><IsTruncated>false</IsTruncated><Contents>",
        "<Error><Code>AccessDenied</Code></Error>",
        "<ListBucketResult/>",
        "<ListBucketResult><IsTruncated>maybe</IsTruncated></ListBucketResult>",
        "<ListBucketResult><IsTruncated>false</IsTruncated><Contents/></ListBucketResult>",
        "<ListBucketResult><IsTruncated>true</IsTruncated></ListBucketResult>",
        "<ListBucketResult><IsTruncated>false</IsTruncated><KeyCount>1</KeyCount></ListBucketResult>",
    ] {
        check_scan(&[(200, body)], false)?;
    }
    Ok(())
}

#[test]
fn remote_scan_requires_all_pages_and_successful_object_reads() -> Result<()> {
    let first = "<ListBucketResult><IsTruncated>true</IsTruncated><NextContinuationToken>two</NextContinuationToken></ListBucketResult>";
    check_scan(&[(200, first), (503, "Unavailable")], false)?;
    check_scan(&[(200, first), (200, "<html/>")], false)?;
    check_scan(&[(200, first), (200, first)], false)?;
    // The bucket has no objects in the fixture. Reading this listed object returns 404.
    let missing = "<ListBucketResult><IsTruncated>false</IsTruncated><Contents><Key>gone.png</Key><Size>1</Size><LastModified>2025-06-15T10:00:00Z</LastModified></Contents></ListBucketResult>";
    check_scan(&[(200, missing)], false)
}

#[test]
fn remote_scan_prunes_after_valid_empty_listing() -> Result<()> {
    check_scan(&[(200, "<ListBucketResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><Name>sample</Name><KeyCount>0</KeyCount><IsTruncated>false</IsTruncated></ListBucketResult>")], true)
}
