use super::*;
use kxed_core::http::StatusCode;
use std::sync::atomic::Ordering;
use std::time::Duration;

#[tokio::test]
async fn concurrent_patches_on_same_session_serialize_without_corruption() {
    let (store, recorder) = RecordingMultipartStore::client();
    recorder.part_delay_ms.store(30, Ordering::Relaxed);
    let sessions = Arc::new(CacheTusSessionStore::new(memory_cache().await));
    let hooks = RecordingHooks::with_prefix("concurrent");
    let config = TusConfig::new()
        .with_part_size(64 * 1024)
        .with_lock_wait(kxed_core::testing::UNTESTED_DEADLINE);
    let service = TusService::new_for_test(store.clone(), sessions, hooks, config).unwrap();
    let router = mount_router(&service);

    let payload = deterministic_bytes(140_000);
    let meta = encode_metadata(&[("filename", "raced.bin")]);
    let (status, created) = create_session(&router, payload.len() as u64, Some(&meta)).await;
    assert_eq!(status, StatusCode::CREATED);
    let location = header_str(&created, "location").to_owned();

    let first_half = payload.slice(0..70_000);
    let second_half = payload.slice(70_000..140_000);

    let (resp_a, resp_b) = tokio::join!(
        patch_chunk(&router, &location, 0, first_half.clone(), None),
        patch_chunk(&router, &location, 0, first_half.clone(), None),
    );
    let statuses = [resp_a.status(), resp_b.status()];
    assert!(
        statuses.contains(&StatusCode::NO_CONTENT) && statuses.contains(&StatusCode::CONFLICT),
        "expected one 204 and one 409, got {statuses:?}"
    );

    let final_resp = patch_chunk(&router, &location, 70_000, second_half, None).await;
    assert_eq!(final_resp.status(), StatusCode::NO_CONTENT);

    let stored = store
        .get(&ObjectPath::from("concurrent/raced.bin"))
        .await
        .unwrap();
    assert_eq!(sha256_bytes(&stored), sha256_bytes(&payload));
}

#[tokio::test]
async fn session_store_cas_rejects_stale_snapshot_after_concurrent_update() {
    let sessions = CacheTusSessionStore::new(memory_cache().await);
    let initial = TusSession {
        upload_id: "0123456789abcdef0123456789abcdef".to_owned(),
        target_path: "a/b.bin".to_owned(),
        upload_length: 100,
        offset: 0,
        version: 0,
        metadata: Default::default(),
        created_at_ms: 1_000,
        expires_at_ms: 60_000,
        storage: super::session::TusStorageState::SingleStaging {
            tail_key: ".tus-staging/test/tail".to_owned(),
            tail_len: 0,
        },
        snapshot: Vec::new(),
    };
    let retention = kxed_core::testing::UNTESTED_LEASE;
    assert!(sessions.create(&initial, retention).await.unwrap());

    let loaded_a = sessions.get(&initial.upload_id).await.unwrap().unwrap();
    let loaded_b = sessions.get(&initial.upload_id).await.unwrap().unwrap();

    let mut next_a = loaded_a.clone();
    next_a.offset = 50;
    next_a.version = 1;
    assert!(
        sessions
            .compare_and_swap(&loaded_a, &next_a, retention)
            .await
            .unwrap()
    );

    let mut next_b = loaded_b.clone();
    next_b.offset = 60;
    next_b.version = 1;
    assert!(
        !sessions
            .compare_and_swap(&loaded_b, &next_b, retention)
            .await
            .unwrap()
    );

    let latest = sessions.get(&initial.upload_id).await.unwrap().unwrap();
    assert_eq!(latest.offset, 50);
    assert_eq!(latest.version, 1);
}

#[tokio::test]
async fn sweep_expired_aborts_orphan_multipart_parts_and_local_staging_files() {
    let (mp_store, recorder) = RecordingMultipartStore::client();
    let mp_sessions = Arc::new(CacheTusSessionStore::new(memory_cache().await));
    let short_life = Duration::from_millis(20);
    let mp_config = TusConfig::new()
        .with_part_size(64 * 1024)
        .with_session_lifetime(short_life);
    let mp_service = TusService::new_for_test(
        mp_store.clone(),
        mp_sessions,
        RecordingHooks::with_prefix("orphans"),
        mp_config,
    )
    .unwrap();
    let mp_router = mount_router(&mp_service);

    let (status, created) = create_session(&mp_router, 200_000, None).await;
    assert_eq!(status, StatusCode::CREATED);
    let location = header_str(&created, "location").to_owned();
    let upload_id = location.rsplit('/').next().unwrap().to_owned();
    let tail_path = ObjectPath::from(format!(".tus-staging/{upload_id}/tail"));

    let chunk = deterministic_bytes(140_000);
    let patched = patch_chunk(&mp_router, &location, 0, chunk, None).await;
    assert_eq!(patched.status(), StatusCode::NO_CONTENT);
    assert_eq!(recorder.parts.lock().unwrap().len(), 2);
    assert!(mp_store.exists(&tail_path).await.unwrap());

    let dir = tempfile::tempdir().unwrap();
    let local_store = ObjectStoreClient::local(dir.path()).unwrap();
    let local_config = TusConfig::new().with_session_lifetime(short_life);
    let local_service = TusService::with_cache(
        local_store,
        memory_cache().await,
        RecordingHooks::with_prefix("local-orphans"),
        local_config,
    )
    .unwrap();
    let local_router = mount_router(&local_service);
    let (local_status, local_created) = create_session(&local_router, 50_000, None).await;
    assert_eq!(local_status, StatusCode::CREATED);
    let local_loc = header_str(&local_created, "location").to_owned();
    let local_id = local_loc.rsplit('/').next().unwrap().to_owned();
    let local_file = dir
        .path()
        .join(".tus-staging")
        .join(format!("{local_id}.part"));
    let _ = patch_chunk(
        &local_router,
        &local_loc,
        0,
        deterministic_bytes(4_096),
        None,
    )
    .await;
    assert!(local_file.exists());

    tokio::time::sleep(Duration::from_millis(60)).await;

    let mp_report = mp_service.sweep_expired().await;
    assert_eq!(mp_report.expired, 1);
    assert_eq!(mp_report.aborted_parts, 2);
    assert_eq!(mp_report.errors, 0);
    assert_eq!(recorder.aborted.lock().unwrap().len(), 1);
    assert!(!mp_store.exists(&tail_path).await.unwrap());
    assert_eq!(
        head_session(&mp_router, &location).await.status(),
        StatusCode::NOT_FOUND
    );

    let local_report = local_service.sweep_expired().await;
    assert_eq!(local_report.expired, 1);
    assert_eq!(local_report.aborted_parts, 0);
    assert_eq!(local_report.errors, 0);
    assert!(!local_file.exists());
    assert_eq!(
        head_session(&local_router, &local_loc).await.status(),
        StatusCode::NOT_FOUND
    );
}
