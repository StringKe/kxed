use crate::stalled_reads;
use kxed_core::CallFailure;
use kxed_plugin_object_store::object_store::path::Path;
use kxed_plugin_object_store::object_store::signer::Method;
use kxed_plugin_object_store::object_store::{memory::InMemory, Error};
use kxed_plugin_object_store::{ObjectStoreError, ObjectStores};
use std::sync::Arc;
use std::time::Duration;

fn stores() -> ObjectStores {
    ObjectStores::new(Arc::new(InMemory::new()))
}

#[tokio::test]
async fn a_reader_returns_the_object_in_chunks_of_the_chosen_size() {
    let stores = stores();
    let path = Path::from("exports/report.csv");
    stores.put(&path, "0123456789").await.unwrap();
    let mut reader = stores.reader(&path).await.unwrap().with_chunk_size(4);
    assert_eq!(reader.meta().size, 10);
    let mut chunks = Vec::new();
    while let Some(chunk) = reader.next_chunk().await.unwrap() {
        chunks.push(String::from_utf8(chunk.to_vec()).unwrap());
    }
    assert_eq!(chunks, ["0123", "4567", "89"]);
    assert!(reader.next_chunk().await.unwrap().is_none());
    assert_eq!(
        stores.get_range(&path, 2..5).await.unwrap().as_ref(),
        b"234"
    );
    assert_eq!(stores.head(&path).await.unwrap().size, 10);
}

#[tokio::test]
async fn a_reader_refuses_to_mix_two_versions_of_the_object() {
    let stores = stores();
    let path = Path::from("exports/report.csv");
    stores.put(&path, "old-old-old").await.unwrap();
    let mut reader = stores.reader(&path).await.unwrap().with_chunk_size(4);
    assert_eq!(
        reader.next_chunk().await.unwrap().unwrap().as_ref(),
        b"old-"
    );
    stores.put(&path, "new-new-new").await.unwrap();
    let error = reader.next_chunk().await.unwrap_err();
    assert!(
        matches!(error, ObjectStoreError::Store(Error::Precondition { .. })),
        "{error:?}"
    );
    let missing = stores.reader(&Path::from("absent")).await.unwrap_err();
    assert!(missing.is_not_found(), "{missing}");
}

#[tokio::test]
async fn a_writer_publishes_the_object_only_on_finish() {
    let stores = stores();
    let path = Path::from("exports/large.bin");
    let mut writer = stores.writer(&path).await.unwrap();
    for part in ["alpha-", "beta-", "gamma"] {
        writer.write(part.into()).await.unwrap();
    }
    assert!(stores.get(&path).await.unwrap_err().is_not_found());
    writer.finish().await.unwrap();
    assert_eq!(
        stores.get(&path).await.unwrap().as_ref(),
        b"alpha-beta-gamma"
    );

    let abandoned = Path::from("exports/abandoned.bin");
    let mut writer = stores.writer(&abandoned).await.unwrap();
    writer.write("partial".into()).await.unwrap();
    writer.abort().await.unwrap();
    assert!(stores.get(&abandoned).await.unwrap_err().is_not_found());
}

#[tokio::test]
async fn every_read_path_reports_a_missing_object_as_not_found() {
    let stores = stores();
    let path = Path::from("exports/missing.csv");
    let errors = [
        stores.get(&path).await.unwrap_err(),
        stores.get_range(&path, 0..4).await.unwrap_err(),
        stores.head(&path).await.unwrap_err(),
        stores.reader(&path).await.unwrap_err(),
    ];
    for error in errors {
        assert!(error.is_not_found(), "{error}");
        assert_eq!(error.code(), "object_store_not_found");
    }
    stores.put(&path, "rows").await.unwrap();
    stores.delete(&path).await.unwrap();
    assert!(stores.get(&path).await.unwrap_err().is_not_found());
}

#[tokio::test]
async fn a_reader_with_a_chunk_larger_than_the_object_returns_it_once() {
    let stores = stores();
    let path = Path::from("exports/small.txt");
    stores.put(&path, "abc").await.unwrap();
    let mut reader = stores.reader(&path).await.unwrap().with_chunk_size(1024);
    assert_eq!(reader.next_chunk().await.unwrap().unwrap().as_ref(), b"abc");
    assert!(reader.next_chunk().await.unwrap().is_none());

    let empty = Path::from("exports/empty.txt");
    stores.put(&empty, "").await.unwrap();
    let mut reader = stores.reader(&empty).await.unwrap();
    assert_eq!(reader.meta().size, 0);
    assert!(reader.next_chunk().await.unwrap().is_none());
}

#[tokio::test]
async fn signing_needs_a_signer_and_reads_stay_bounded() {
    let error = stores()
        .signed_url(Method::GET, &Path::from("a"), Duration::from_secs(60))
        .await
        .unwrap_err();
    assert!(matches!(error, ObjectStoreError::Unsigned), "{error:?}");
    assert_eq!(error.code(), "object_store_error");

    let stalled = stalled_reads(Duration::from_millis(100));
    let error = stalled.reader(&Path::from("a")).await.unwrap_err();
    assert!(error.is_unavailable(), "{error}");
}
