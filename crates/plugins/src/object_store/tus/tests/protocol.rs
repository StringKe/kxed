use super::*;
use crate::object_store::tus::protocol::format_http_date;
use kxed_core::http::{Method, Request, StatusCode, header};
use kxed_core::{AppErr, CallFailure};

#[tokio::test]
async fn options_advertises_tus_capabilities_and_limits() {
    let store = ObjectStoreClient::memory();
    let hooks = RecordingHooks::with_prefix("files");
    let config = TusConfig::new().with_max_size(100 * 1024 * 1024);
    let service = TusService::with_cache(store, memory_cache().await, hooks, config).unwrap();
    let router = mount_router(&service);

    let request = Request::builder()
        .method(Method::OPTIONS)
        .uri("/uploads")
        .body(Body::empty())
        .unwrap();
    let response = send(&router, request).await;

    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert_eq!(header_str(&response, "tus-resumable"), "1.0.0");
    assert_eq!(header_str(&response, "tus-version"), "1.0.0");
    assert_eq!(header_str(&response, "tus-max-size"), "104857600");
    assert_eq!(
        header_str(&response, "tus-extension"),
        "creation,termination,checksum"
    );
    assert_eq!(header_str(&response, "tus-checksum-algorithm"), "sha256");
}

#[tokio::test]
async fn production_config_enforces_five_mib_minimum_part_size_and_clean_staging_prefix() {
    let store = ObjectStoreClient::memory();
    let hooks = RecordingHooks::with_prefix("files");
    let small = TusConfig::new().with_part_size(64 * 1024);
    assert!(matches!(small.validate(), Err(TusError::InvalidConfig(_))));
    assert!(matches!(
        TusService::with_cache(store.clone(), memory_cache().await, hooks.clone(), small),
        Err(TusError::InvalidConfig(_))
    ));

    let traversal = TusConfig::new().with_staging_prefix("../escape");
    assert!(matches!(
        traversal.validate(),
        Err(TusError::InvalidConfig(_))
    ));

    let exact_min = TusConfig::new().with_part_size(MIN_PART_SIZE_BYTES);
    assert!(exact_min.validate().is_ok());
    assert!(TusService::with_cache(store, memory_cache().await, hooks, exact_min).is_ok());
}

#[test]
fn http_date_formatter_matches_rfc7231_reference_timestamps() {
    assert_eq!(format_http_date(0), "Thu, 01 Jan 1970 00:00:00 GMT");
    assert_eq!(
        format_http_date(1_403_712_000),
        "Wed, 25 Jun 2014 16:00:00 GMT"
    );
    assert_eq!(
        format_http_date(1_709_164_800),
        "Thu, 29 Feb 2024 00:00:00 GMT"
    );
}

#[tokio::test]
async fn protocol_rejects_bad_version_headers_metadata_offset_checksum_and_size() {
    let (store, _) = RecordingMultipartStore::client();
    let hooks = RecordingHooks::with_prefix("uploads");
    let sessions = Arc::new(CacheTusSessionStore::new(memory_cache().await));
    let config = TusConfig::new()
        .with_max_size(128 * 1024)
        .with_part_size(64 * 1024);
    let service = TusService::new_for_test(store, sessions, hooks, config).unwrap();
    let router = mount_router(&service);

    let missing_version = Request::builder()
        .method(Method::POST)
        .uri("/uploads")
        .header("Upload-Length", "16")
        .body(Body::empty())
        .unwrap();
    let resp = send(&router, missing_version).await;
    assert_eq!(resp.status(), StatusCode::PRECONDITION_FAILED);
    assert_eq!(header_str(&resp, "tus-version"), "1.0.0");

    let (status, _) = create_session(&router, 256 * 1024, None).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);

    let (status, _) = create_session(&router, 16, Some("filename !!!not_base64!!!")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _) = create_session(&router, 16, Some("key YQ==,key Yg==")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, created) = create_session(&router, 16, Some("flag,filename dGVzdC50eHQ=")).await;
    assert_eq!(status, StatusCode::CREATED);
    let location = header_str(&created, "location").to_owned();
    assert!(location.starts_with("/uploads/"), "{location}");
    assert!(!header_str(&created, "upload-expires").is_empty());

    let wrong_ct = Request::builder()
        .method(Method::PATCH)
        .uri(&location)
        .header("Tus-Resumable", TUS_VERSION)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header("Upload-Offset", "0")
        .body(Body::from("abcd"))
        .unwrap();
    assert_eq!(
        send(&router, wrong_ct).await.status(),
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    );

    let wrong_offset = patch_chunk(&router, &location, 4, Bytes::from_static(b"abcd"), None).await;
    assert_eq!(wrong_offset.status(), StatusCode::CONFLICT);

    let bad_checksum = patch_chunk(
        &router,
        &location,
        0,
        Bytes::from_static(b"abcd"),
        Some(sha256_header(b"different")),
    )
    .await;
    assert_eq!(bad_checksum.status().as_u16(), 460);

    let bad_algo = patch_chunk(
        &router,
        &location,
        0,
        Bytes::from_static(b"abcd"),
        Some("md5 AAAAAAAAAAAAAAAAAAAAAA==".to_owned()),
    )
    .await;
    assert_eq!(bad_algo.status(), StatusCode::BAD_REQUEST);

    let overflow = patch_chunk(&router, &location, 0, Bytes::from(vec![1_u8; 32]), None).await;
    assert_eq!(overflow.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn zero_length_upload_completes_on_creation_and_hooks_or_read_only_block_creation() {
    let store = ObjectStoreClient::memory();
    let hooks = RecordingHooks::with_prefix("empty");
    let service = TusService::with_cache(
        store.clone(),
        memory_cache().await,
        hooks.clone(),
        TusConfig::new(),
    )
    .unwrap();
    let router = mount_router(&service);

    let meta = encode_metadata(&[("filename", "zero.txt")]);
    let (status, created) = create_session(&router, 0, Some(&meta)).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(header_str(&created, "upload-offset"), "0");
    assert_eq!(
        store
            .get(&ObjectPath::from("empty/zero.txt"))
            .await
            .unwrap(),
        Bytes::new()
    );
    assert_eq!(hooks.completed.lock().unwrap().len(), 1);

    let denied_service = TusService::with_cache(
        store.clone(),
        memory_cache().await,
        RecordingHooks::denying(),
        TusConfig::new(),
    )
    .unwrap();
    let (denied_status, _) = create_session(&mount_router(&denied_service), 10, None).await;
    assert_eq!(denied_status, StatusCode::FORBIDDEN);

    let read_only_store = ObjectStoreClient::memory().scoped(&ObjectPath::from("ro"), true);
    let ro_service = TusService::with_cache(
        read_only_store,
        memory_cache().await,
        RecordingHooks::with_prefix("ro"),
        TusConfig::new(),
    )
    .unwrap();
    let (ro_status, _) = create_session(&mount_router(&ro_service), 10, None).await;
    assert_eq!(ro_status, StatusCode::FORBIDDEN);
}

#[test]
fn tus_errors_map_to_expected_object_store_codes_and_statuses() {
    let cases = [
        (
            TusError::UnsupportedVersion,
            StatusCode::PRECONDITION_FAILED,
            "object_store_tus_version_unsupported",
        ),
        (
            TusError::UnsupportedMediaType,
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "object_store_tus_media_type_unsupported",
        ),
        (
            TusError::InvalidHeader("Upload-Offset"),
            StatusCode::BAD_REQUEST,
            "object_store_invalid_tus_header",
        ),
        (
            TusError::InvalidMetadata("bad".into()),
            StatusCode::BAD_REQUEST,
            "object_store_invalid_tus_metadata",
        ),
        (
            TusError::ChecksumMismatch,
            StatusCode::from_u16(460).unwrap(),
            "object_store_tus_checksum_mismatch",
        ),
        (
            TusError::TooLarge { max_bytes: 10 },
            StatusCode::PAYLOAD_TOO_LARGE,
            "object_store_tus_too_large",
        ),
        (
            TusError::OffsetConflict {
                expected: 1,
                actual: 2,
            },
            StatusCode::CONFLICT,
            "object_store_tus_offset_conflict",
        ),
        (
            TusError::NotFound,
            StatusCode::NOT_FOUND,
            "object_store_tus_not_found",
        ),
        (
            TusError::Busy,
            StatusCode::SERVICE_UNAVAILABLE,
            "object_store_tus_busy",
        ),
        (
            TusError::ReadOnly,
            StatusCode::FORBIDDEN,
            "object_store_write_forbidden",
        ),
    ];
    for (error, status, code) in cases {
        assert_eq!(error.code(), code);
        let app_err = AppErr::from(error);
        assert_eq!(app_err.status(), status);
        assert_eq!(app_err.code(), Some(code));
    }
}
