use super::*;
use kxed_core::http::StatusCode;

#[tokio::test]
async fn multipart_upload_enforces_equal_r2_part_sizes_across_nodes_and_cleans_tail() {
    let (store, recorder) = RecordingMultipartStore::client();
    let sessions = Arc::new(CacheTusSessionStore::new(memory_cache().await));
    let hooks_a = RecordingHooks::with_prefix("videos");
    let hooks_b = RecordingHooks::with_prefix("videos");
    let part_size: u64 = 64 * 1024;
    let config = TusConfig::new()
        .with_part_size(part_size)
        .with_max_size(10 * 1024 * 1024)
        .with_staging_prefix(".tus-staging");
    // 两个独立服务实例共享对象存储与会话缓存，模拟跨节点无状态续传。
    let node_a = mount_router(
        &TusService::new_for_test(
            store.clone(),
            sessions.clone(),
            hooks_a.clone(),
            config.clone(),
        )
        .unwrap(),
    );
    let node_b = mount_router(
        &TusService::new_for_test(store.clone(), sessions.clone(), hooks_b.clone(), config)
            .unwrap(),
    );

    let total_len: usize = 210_000;
    let payload = deterministic_bytes(total_len);
    let meta = encode_metadata(&[("filename", "clip.mp4"), ("content_type", "video/mp4")]);

    let (status, created) = create_session(&node_a, total_len as u64, Some(&meta)).await;
    assert_eq!(status, StatusCode::CREATED);
    let location = header_str(&created, "location").to_owned();
    let upload_id = location.rsplit('/').next().unwrap().to_owned();
    let tail_path = ObjectPath::from(format!(".tus-staging/{upload_id}/tail"));

    let head = head_session(&node_b, &location).await;
    assert_eq!(head.status(), StatusCode::OK);
    assert_eq!(header_str(&head, "upload-offset"), "0");
    assert_eq!(header_str(&head, "upload-length"), total_len.to_string());
    assert_eq!(header_str(&head, "cache-control"), "no-store");
    assert_eq!(header_str(&head, "tus-resumable"), TUS_VERSION);

    let chunks = [10_000usize, 25_000, 40_000, 30_000, 50_000, 45_000, 10_000];
    assert_eq!(chunks.iter().sum::<usize>(), total_len);
    let mut offset = 0usize;
    for (idx, chunk_len) in chunks.into_iter().enumerate() {
        let router = if idx % 2 == 0 { &node_a } else { &node_b };
        let slice = payload.slice(offset..offset + chunk_len);
        let checksum = sha256_header(&slice);
        let resp = patch_chunk(router, &location, offset as u64, slice, Some(checksum)).await;
        assert_eq!(resp.status(), StatusCode::NO_CONTENT);
        offset += chunk_len;
        assert_eq!(header_str(&resp, "upload-offset"), offset.to_string());
        if offset < total_len {
            let probe = head_session(&node_a, &location).await;
            assert_eq!(probe.status(), StatusCode::OK);
            assert_eq!(header_str(&probe, "upload-offset"), offset.to_string());
        }
    }

    let final_path = ObjectPath::from("videos/clip.mp4");
    let stored = store.get(&final_path).await.unwrap();
    assert_eq!(stored.len(), total_len);
    assert_eq!(sha256_bytes(&stored), sha256_bytes(&payload));
    assert_eq!(stored, payload);

    // 除末片外每一片必须严格等于 part_size，确保满足 S3 与 Cloudflare R2 的分片契约。
    let created_uploads = recorder.created.lock().unwrap().clone();
    assert_eq!(created_uploads.len(), 1);
    let recorded_parts = recorder.parts.lock().unwrap().clone();
    assert_eq!(recorded_parts.len(), 4);
    let lengths: Vec<usize> = recorded_parts.iter().map(|part| part.len).collect();
    assert_eq!(lengths, vec![65_536, 65_536, 65_536, 13_392]);
    for (expected_idx, part) in recorded_parts.iter().enumerate() {
        assert_eq!(part.part_idx, expected_idx);
        assert_eq!(part.path, "videos/clip.mp4");
        assert_eq!(part.multipart_id, created_uploads[0].1);
    }

    assert!(!store.exists(&tail_path).await.unwrap());
    let completed = hooks_a.completed.lock().unwrap();
    assert_eq!(completed.len(), 1);
    assert_eq!(completed[0].path, final_path);
    assert_eq!(completed[0].size, total_len as u64);
    assert_eq!(
        completed[0].metadata.get("filename").map(String::as_str),
        Some("clip.mp4")
    );
}

#[tokio::test]
async fn small_files_below_part_size_use_single_put_without_multipart() {
    let (store, recorder) = RecordingMultipartStore::client();
    let sessions = Arc::new(CacheTusSessionStore::new(memory_cache().await));
    let hooks = RecordingHooks::with_prefix("docs");
    let config = TusConfig::new().with_part_size(64 * 1024);
    let service = TusService::new_for_test(store.clone(), sessions, hooks.clone(), config).unwrap();
    let router = mount_router(&service);

    let payload = deterministic_bytes(20_000);
    let meta = encode_metadata(&[("filename", "small.pdf")]);
    let (status, created) = create_session(&router, payload.len() as u64, Some(&meta)).await;
    assert_eq!(status, StatusCode::CREATED);
    let location = header_str(&created, "location").to_owned();
    let upload_id = location.rsplit('/').next().unwrap().to_owned();
    let tail_path = ObjectPath::from(format!(".tus-staging/{upload_id}/tail"));

    let mut offset = 0usize;
    for chunk_len in [7_000usize, 8_000, 5_000] {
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
    }

    let final_path = ObjectPath::from("docs/small.pdf");
    let stored = store.get(&final_path).await.unwrap();
    assert_eq!(sha256_bytes(&stored), sha256_bytes(&payload));
    assert!(recorder.created.lock().unwrap().is_empty());
    assert!(recorder.parts.lock().unwrap().is_empty());
    assert!(!store.exists(&tail_path).await.unwrap());
    assert_eq!(hooks.completed.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn delete_terminates_multipart_upload_and_removes_staging_tail() {
    let (store, recorder) = RecordingMultipartStore::client();
    let sessions = Arc::new(CacheTusSessionStore::new(memory_cache().await));
    let hooks = RecordingHooks::with_prefix("aborted");
    let config = TusConfig::new().with_part_size(64 * 1024);
    let service = TusService::new_for_test(store.clone(), sessions, hooks, config).unwrap();
    let router = mount_router(&service);

    let (status, created) = create_session(&router, 200_000, None).await;
    assert_eq!(status, StatusCode::CREATED);
    let location = header_str(&created, "location").to_owned();
    let upload_id = location.rsplit('/').next().unwrap().to_owned();
    let tail_path = ObjectPath::from(format!(".tus-staging/{upload_id}/tail"));

    let chunk = deterministic_bytes(70_000);
    let resp = patch_chunk(&router, &location, 0, chunk, None).await;
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
    assert!(store.exists(&tail_path).await.unwrap());

    let deleted = delete_session(&router, &location).await;
    assert_eq!(deleted.status(), StatusCode::NO_CONTENT);
    assert_eq!(header_str(&deleted, "tus-resumable"), TUS_VERSION);

    let after_head = head_session(&router, &location).await;
    assert_eq!(after_head.status(), StatusCode::NOT_FOUND);
    assert_eq!(recorder.aborted.lock().unwrap().len(), 1);
    assert!(!store.exists(&tail_path).await.unwrap());
}
