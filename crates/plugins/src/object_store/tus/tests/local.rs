use super::*;
use kxed_core::http::StatusCode;

#[tokio::test]
async fn local_disk_uploads_stream_to_staging_and_rename_atomically() {
    let dir = tempfile::tempdir().unwrap();
    let store = ObjectStoreClient::local(dir.path()).unwrap();
    let hooks = RecordingHooks::with_prefix("local-files");
    let config = TusConfig::new().with_max_size(10 * 1024 * 1024);
    let service =
        TusService::with_cache(store.clone(), memory_cache().await, hooks.clone(), config).unwrap();
    let router = mount_router(&service);

    let payload = deterministic_bytes(150_000);
    let meta = encode_metadata(&[("filename", "archive.tar")]);
    let (status, created) = create_session(&router, payload.len() as u64, Some(&meta)).await;
    assert_eq!(status, StatusCode::CREATED);
    let location = header_str(&created, "location").to_owned();
    let upload_id = location.rsplit('/').next().unwrap().to_owned();
    let staging_file = dir
        .path()
        .join(".tus-staging")
        .join(format!("{upload_id}.part"));
    assert!(staging_file.exists());

    let mut offset = 0usize;
    for chunk_len in [40_000usize, 55_000, 55_000] {
        let slice = payload.slice(offset..offset + chunk_len);
        let resp = patch_chunk(
            &router,
            &location,
            offset as u64,
            slice.clone(),
            Some(sha256_header(&slice)),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::NO_CONTENT);
        offset += chunk_len;
        if offset < payload.len() {
            let head = head_session(&router, &location).await;
            assert_eq!(head.status(), StatusCode::OK);
            assert_eq!(header_str(&head, "upload-offset"), offset.to_string());
        }
    }

    let final_path = ObjectPath::from("local-files/archive.tar");
    let stored = store.get(&final_path).await.unwrap();
    assert_eq!(sha256_bytes(&stored), sha256_bytes(&payload));
    assert!(!staging_file.exists());
    assert_eq!(hooks.completed.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn local_disk_delete_removes_staging_file_and_blocks_traversal_ids() {
    let dir = tempfile::tempdir().unwrap();
    let store = ObjectStoreClient::local(dir.path()).unwrap();
    let hooks = RecordingHooks::with_prefix("local-files");
    let service =
        TusService::with_cache(store, memory_cache().await, hooks, TusConfig::new()).unwrap();
    let router = mount_router(&service);

    let (status, created) = create_session(&router, 10_000, None).await;
    assert_eq!(status, StatusCode::CREATED);
    let location = header_str(&created, "location").to_owned();
    let upload_id = location.rsplit('/').next().unwrap().to_owned();
    let staging_file = dir
        .path()
        .join(".tus-staging")
        .join(format!("{upload_id}.part"));

    let resp = patch_chunk(&router, &location, 0, deterministic_bytes(2_000), None).await;
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
    assert!(staging_file.exists());

    let deleted = delete_session(&router, &location).await;
    assert_eq!(deleted.status(), StatusCode::NO_CONTENT);
    assert!(!staging_file.exists());
    assert_eq!(
        head_session(&router, &location).await.status(),
        StatusCode::NOT_FOUND
    );

    let traversal = head_session(&router, "/uploads/..%2Fsecret").await;
    assert_eq!(traversal.status(), StatusCode::NOT_FOUND);
}
