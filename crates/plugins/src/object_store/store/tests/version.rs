use object_store::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tokio::sync::Barrier;

use super::super::{ObjectStoreClient, ObjectStoreError};
use super::version_support::{IgnoringVersionStore, VersionedMemoryStore};

fn is_not_supported(error: &ObjectStoreError) -> bool {
    matches!(
        error,
        ObjectStoreError::Store(object_store::Error::NotSupported { .. })
    )
}

#[tokio::test]
async fn unversioned_backends_reject_versioned_ops_without_touching_current_object() {
    let dir = tempfile::tempdir().unwrap();
    let cases = [
        ("memory", ObjectStoreClient::memory()),
        ("local", ObjectStoreClient::local(dir.path()).unwrap()),
    ];

    for (label, client) in cases {
        let path = Path::from("docs/report.txt");
        let missing = Path::from("docs/absent.txt");
        client.put(&path, "V1").await.unwrap();
        client.put(&path, "V2").await.unwrap();

        for target in [&path, &missing] {
            for version in ["missing-v0", ""] {
                assert!(
                    is_not_supported(&client.head_version(target, version).await.unwrap_err()),
                    "{label}"
                );
                assert!(
                    is_not_supported(&client.get_version(target, version).await.unwrap_err()),
                    "{label}"
                );
                assert!(
                    is_not_supported(&client.delete_version(target, version).await.unwrap_err()),
                    "{label}"
                );
            }
        }

        assert!(client.exists(&path).await.unwrap());
        assert_eq!(client.get(&path).await.unwrap().as_ref(), b"V2");

        let plain = Path::from("docs/plain.txt");
        client.put(&plain, "control").await.unwrap();
        client.delete(&plain).await.unwrap();
        assert!(!client.exists(&plain).await.unwrap());
    }
}

#[tokio::test]
async fn custom_store_that_ignores_version_is_rejected_for_reads_and_deletes() {
    for returned_version in [None, Some("v2-actual".to_owned())] {
        let store = Arc::new(IgnoringVersionStore {
            inner: object_store::memory::InMemory::new(),
            returned_version,
        });
        let client = ObjectStoreClient::new(store);
        let path = Path::from("docs/report.txt");
        client.put(&path, "V1").await.unwrap();
        client.put(&path, "V2").await.unwrap();

        assert!(is_not_supported(
            &client.head_version(&path, "missing-v0").await.unwrap_err()
        ));
        assert!(is_not_supported(
            &client.get_version(&path, "missing-v0").await.unwrap_err()
        ));
        assert!(is_not_supported(
            &client
                .delete_version(&path, "missing-v0")
                .await
                .unwrap_err()
        ));
        assert_eq!(client.get(&path).await.unwrap().as_ref(), b"V2");
    }
}

#[tokio::test]
async fn native_versioned_backend_reads_deletes_and_survives_concurrent_overwrite() {
    let backend = Arc::new(VersionedMemoryStore::default());
    let client = ObjectStoreClient::new(backend.clone()).with_version_deleter(backend.clone());
    let path = Path::from("docs/report.txt");

    let v1 = client.put(&path, "V1").await.unwrap().version.unwrap();
    let v2 = client.put(&path, "V2").await.unwrap().version.unwrap();
    assert_ne!(v1, v2);

    let meta_v1 = client.head_version(&path, &v1).await.unwrap();
    assert_eq!(meta_v1.version.as_deref(), Some(v1.as_str()));
    assert_eq!(meta_v1.size, 2);
    assert_eq!(
        client.get_version(&path, &v1).await.unwrap().as_ref(),
        b"V1"
    );
    assert_eq!(
        client.get_version(&path, &v2).await.unwrap().as_ref(),
        b"V2"
    );

    assert!(
        client
            .head_version(&path, "missing-v0")
            .await
            .unwrap_err()
            .is_not_found()
    );
    assert!(
        client
            .get_version(&path, "missing-v0")
            .await
            .unwrap_err()
            .is_not_found()
    );
    assert!(
        client
            .delete_version(&path, "missing-v0")
            .await
            .unwrap_err()
            .is_not_found()
    );
    assert!(is_not_supported(
        &client.delete_version(&path, "").await.unwrap_err()
    ));

    // 并发覆盖：在原生 delete_version(v1) 期间写入 v3，v1 被删且 v2/v3 完好，不走先查后删。
    let barrier = Arc::new(Barrier::new(2));
    backend.set_delete_gate(Some(barrier.clone()));
    backend.head_calls.store(0, Ordering::SeqCst);
    backend.plain_delete_calls.store(0, Ordering::SeqCst);
    backend.version_delete_calls.store(0, Ordering::SeqCst);

    let del_client = client.clone();
    let del_path = path.clone();
    let del_v1 = v1.clone();
    let delete_task =
        tokio::spawn(async move { del_client.delete_version(&del_path, &del_v1).await });

    barrier.wait().await;
    let v3 = client.put(&path, "V3").await.unwrap().version.unwrap();
    barrier.wait().await;

    delete_task.await.unwrap().unwrap();
    backend.set_delete_gate(None);

    assert_eq!(backend.head_calls.load(Ordering::SeqCst), 0);
    assert_eq!(backend.plain_delete_calls.load(Ordering::SeqCst), 0);
    assert_eq!(backend.version_delete_calls.load(Ordering::SeqCst), 1);

    assert!(
        client
            .get_version(&path, &v1)
            .await
            .unwrap_err()
            .is_not_found()
    );
    assert_eq!(
        client.get_version(&path, &v2).await.unwrap().as_ref(),
        b"V2"
    );
    assert_eq!(
        client.get_version(&path, &v3).await.unwrap().as_ref(),
        b"V3"
    );
    assert_eq!(client.get(&path).await.unwrap().as_ref(), b"V3");
}

#[tokio::test]
async fn version_read_only_backend_without_deleter_rejects_delete_version() {
    let backend = Arc::new(VersionedMemoryStore::default());
    let client = ObjectStoreClient::new(backend.clone());
    let path = Path::from("docs/report.txt");

    let v1 = client.put(&path, "V1").await.unwrap().version.unwrap();
    assert_eq!(
        client.get_version(&path, &v1).await.unwrap().as_ref(),
        b"V1"
    );

    backend.head_calls.store(0, Ordering::SeqCst);
    backend.plain_delete_calls.store(0, Ordering::SeqCst);
    assert!(is_not_supported(
        &client.delete_version(&path, &v1).await.unwrap_err()
    ));
    assert_eq!(backend.head_calls.load(Ordering::SeqCst), 0);
    assert_eq!(backend.plain_delete_calls.load(Ordering::SeqCst), 0);
    assert_eq!(client.get(&path).await.unwrap().as_ref(), b"V1");
}

#[tokio::test]
async fn scoped_prefix_and_read_only_wrap_versioned_delete() {
    let backend = Arc::new(VersionedMemoryStore::default());
    let base = ObjectStoreClient::new(backend.clone()).with_version_deleter(backend.clone());
    let prefixed = base.clone().scoped(&Path::from("tenant_a"), false);
    let read_only = base.scoped(&Path::from("tenant_a"), true);
    let key = Path::from("docs/report.txt");
    let full = Path::from("tenant_a/docs/report.txt");

    let v1 = prefixed.put(&key, "V1").await.unwrap().version.unwrap();
    let v2 = prefixed.put(&key, "V2").await.unwrap().version.unwrap();

    assert_eq!(
        read_only.get_version(&key, &v1).await.unwrap().as_ref(),
        b"V1"
    );
    assert!(matches!(
        read_only.delete_version(&key, &v1).await.unwrap_err(),
        ObjectStoreError::ReadOnly
    ));
    let raw_deleter = read_only
        .version_deleter()
        .expect("read-only disk still wraps version deleter");
    assert!(matches!(
        read_only
            .bounded(raw_deleter.delete_version(&key, &v1))
            .await
            .unwrap_err(),
        ObjectStoreError::ReadOnly
    ));

    prefixed.delete_version(&key, &v1).await.unwrap();
    assert!(
        prefixed
            .get_version(&key, &v1)
            .await
            .unwrap_err()
            .is_not_found()
    );
    assert_eq!(
        prefixed.get_version(&key, &v2).await.unwrap().as_ref(),
        b"V2"
    );
    assert_eq!(
        ObjectStoreClient::new(backend)
            .get_version(&full, &v2)
            .await
            .unwrap()
            .as_ref(),
        b"V2"
    );
}
