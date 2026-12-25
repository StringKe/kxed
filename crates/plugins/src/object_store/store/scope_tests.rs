use crate::object_store::{ObjectStoreClient, ObjectStoreError};
use bytes::Bytes;
use object_store::PutMultipartOptions;
use object_store::multipart::PartId;
use object_store::path::Path;
use std::sync::Arc;

#[tokio::test]
async fn a_prefixed_disk_routes_multipart_uploads_under_its_prefix() {
    let raw = Arc::new(object_store::memory::InMemory::new());
    let base = ObjectStoreClient::new(raw.clone()).with_multipart_store(raw.clone());
    let scoped = base.scoped(&Path::from("tenant_a"), false);
    let multipart = scoped
        .multipart_store()
        .expect("prefixed client preserves multipart store");
    let key = Path::from("uploads/doc.bin");
    let id = scoped
        .bounded(multipart.create_multipart(&key))
        .await
        .unwrap();
    let part0 = scoped
        .bounded(multipart.put_part(&key, &id, 0, Bytes::from_static(b"hello ").into()))
        .await
        .unwrap();
    let part1 = scoped
        .bounded(multipart.put_part(&key, &id, 1, Bytes::from_static(b"world").into()))
        .await
        .unwrap();
    scoped
        .bounded(multipart.complete_multipart(&key, &id, vec![part0, part1]))
        .await
        .unwrap();

    assert_eq!(
        scoped.get(&key).await.unwrap(),
        Bytes::from_static(b"hello world")
    );
    let full = Path::from("tenant_a/uploads/doc.bin");
    assert_eq!(
        ObjectStoreClient::new(raw).get(&full).await.unwrap(),
        Bytes::from_static(b"hello world")
    );
}

#[tokio::test]
async fn a_read_only_disk_refuses_all_multipart_operations() {
    let disk = ObjectStoreClient::memory().scoped(&Path::from("archive"), true);
    assert!(disk.is_read_only());
    let multipart = disk
        .multipart_store()
        .expect("memory client exposes multipart store");
    let key = Path::from("2026/data.bin");
    let id = "upload-id".to_owned();

    let create = disk
        .bounded(multipart.create_multipart(&key))
        .await
        .unwrap_err();
    assert!(matches!(create, ObjectStoreError::ReadOnly), "{create:?}");

    let create_opts = disk
        .bounded(multipart.create_multipart_opts(&key, PutMultipartOptions::default()))
        .await
        .unwrap_err();
    assert!(
        matches!(create_opts, ObjectStoreError::ReadOnly),
        "{create_opts:?}"
    );

    let put_part = disk
        .bounded(multipart.put_part(&key, &id, 0, Bytes::from_static(b"abc").into()))
        .await
        .unwrap_err();
    assert!(
        matches!(put_part, ObjectStoreError::ReadOnly),
        "{put_part:?}"
    );

    let complete = disk
        .bounded(multipart.complete_multipart(
            &key,
            &id,
            vec![PartId {
                content_id: "p0".to_owned(),
            }],
        ))
        .await
        .unwrap_err();
    assert!(
        matches!(complete, ObjectStoreError::ReadOnly),
        "{complete:?}"
    );

    let abort = disk
        .bounded(multipart.abort_multipart(&key, &id))
        .await
        .unwrap_err();
    assert!(matches!(abort, ObjectStoreError::ReadOnly), "{abort:?}");
}

#[cfg(feature = "object-store-s3")]
#[tokio::test]
async fn a_read_only_s3_disk_signs_reads_and_opts_but_refuses_writes() {
    use crate::object_store::{S3Config, SignedUrlOptions};
    use kxed_core::ConfigSection;
    use kxed_core::http::HeaderValue;
    use kxed_core::http::header::CONTENT_TYPE;
    use object_store::signer::Method;
    use std::time::Duration;

    let mut settings: S3Config = serde_json::from_value(S3Config::defaults()).unwrap();
    settings.bucket = "media".to_owned();
    settings.access_key_id = "AKIAEXAMPLE".into();
    settings.secret_access_key = "secret".into();
    let writable = ObjectStoreClient::s3(&settings)
        .unwrap()
        .scoped(&Path::from("archive"), false);
    let read_only = ObjectStoreClient::s3(&settings)
        .unwrap()
        .scoped(&Path::from("archive"), true);
    let key = Path::from("2026/report.csv");
    let ttl = Duration::from_secs(60);
    let options = SignedUrlOptions::new()
        .with_query([("partNumber", "1"), ("uploadId", "u1")])
        .with_signed_header(CONTENT_TYPE, HeaderValue::from_static("text/csv"));

    let put_url = writable
        .signed_url_opts(Method::PUT, &key, ttl, &options)
        .await
        .unwrap();
    assert!(
        put_url.path().ends_with("/archive/2026/report.csv"),
        "{put_url}"
    );
    let query = put_url.query().unwrap_or_default();
    assert!(query.contains("partNumber=1"), "{put_url}");
    assert!(query.contains("uploadId=u1"), "{put_url}");
    assert!(query.contains("content-type"), "{put_url}");

    let get_url = read_only
        .signed_url_opts(Method::GET, &key, ttl, &SignedUrlOptions::new())
        .await
        .unwrap();
    assert!(
        get_url.path().ends_with("/archive/2026/report.csv"),
        "{get_url}"
    );
    read_only.signed_url(Method::HEAD, &key, ttl).await.unwrap();

    for method in [Method::PUT, Method::POST, Method::DELETE] {
        let error = read_only
            .signed_url(method.clone(), &key, ttl)
            .await
            .unwrap_err();
        assert!(
            matches!(error, ObjectStoreError::ReadOnly),
            "{method}: {error:?}"
        );
        let opts_error = read_only
            .signed_url_opts(method.clone(), &key, ttl, &options)
            .await
            .unwrap_err();
        assert!(
            matches!(opts_error, ObjectStoreError::ReadOnly),
            "{method}: {opts_error:?}"
        );
        let signer = read_only.signer().expect("the S3 disk keeps a signer");
        assert!(signer.signed_url(method, &key, ttl).await.is_err());
    }
}
