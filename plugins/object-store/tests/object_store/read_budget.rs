//! 句柄的读缓冲额度：读进内存的当前段与预取段都占额度，额度不够时不预取、退回逐段读取，`download` 按一个完整段准入，不够时回 503。

use axum::http::{HeaderMap, StatusCode};
use http_body_util::BodyExt;
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::{AppErr, CallFailure, ConfigLoader};
use kxed_plugin_object_store::object_store::path::Path;
use kxed_plugin_object_store::{
    ObjectStoreError, ObjectStorePlugin, ObjectStoreSettings, ObjectStores, S3Settings,
};

const KIB: usize = 1024;
const MIB: usize = 1024 * KIB;

fn content(len: usize) -> Vec<u8> {
    (0..len).map(|index| (index % 251) as u8).collect()
}

/// 首段占满额度的下载还在进行时，第二个下载在发响应头之前得到 `Busy`，转成 503 `object_store_busy`；前一个结束后照常下发。
#[tokio::test]
async fn a_download_without_budget_for_its_first_chunk_is_refused_before_any_header() {
    let stores = ObjectStores::memory().with_read_buffer_bytes(64 * KIB as u64);
    let path = Path::from("exports/video.mp4");
    let body = content(200 * KIB);
    stores.put(&path, body.clone()).await.unwrap();
    let request = HeaderMap::new();
    let first = stores.download(&path, "video.mp4", &request).await.unwrap();
    let refused = stores.download(&path, "video.mp4", &request).await;
    let error = refused.expect_err("the first download holds the whole budget");
    assert!(matches!(error, ObjectStoreError::Busy), "{error:?}");
    assert_eq!(CallFailure::code(&error), "object_store_busy");
    let response = AppErr::from(error);
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(response.code(), Some("object_store_busy"));
    drop(first);
    let again = stores.inline(&path, "video/mp4", &request).await.unwrap();
    assert_eq!(again.status(), StatusCode::OK);
    let received = again.into_body().collect().await.unwrap().to_bytes();
    assert!(
        received.as_ref() == body.as_slice(),
        "the body is not the object"
    );
}

/// 额度只够一段时不预取：逐段读出的内容仍是整个对象。
#[tokio::test]
async fn a_budget_for_one_chunk_still_reads_the_whole_object() {
    let stores = ObjectStores::memory().with_read_buffer_bytes(100 * KIB as u64);
    let path = Path::from("exports/report.csv");
    let body = content(1024 * KIB);
    stores.put(&path, body.clone()).await.unwrap();
    let reader = stores.reader(&path).await.unwrap();
    let mut reader = reader.with_chunk_size(64 * KIB as u64);
    let mut joined = Vec::new();
    while let Some(chunk) = reader.next_chunk().await.unwrap() {
        assert!(chunk.len() <= 64 * KIB, "{}", chunk.len());
        joined.extend_from_slice(&chunk);
    }
    assert!(joined == body, "the chunks do not add up to the object");
}

/// 交出一段后，这一段与预取的下一段一起占着额度；读者被丢弃时两段的额度都归还。
#[tokio::test]
async fn the_chunk_handed_out_and_the_prefetched_one_both_hold_budget() {
    let stores = ObjectStores::memory().with_read_buffer_bytes(128 * KIB as u64);
    let (large, small) = (Path::from("exports/large.bin"), Path::from("exports/a.txt"));
    stores.put(&large, content(1024 * KIB)).await.unwrap();
    stores.put(&small, "a").await.unwrap();
    let request = HeaderMap::new();
    let reader = stores.reader(&large).await.unwrap();
    let mut reader = reader.with_chunk_size(64 * KIB as u64);
    assert_eq!(reader.next_chunk().await.unwrap().unwrap().len(), 64 * KIB);
    let refused = stores.download(&small, "a.txt", &request).await;
    assert!(
        matches!(refused, Err(ObjectStoreError::Busy)),
        "{refused:?}"
    );
    drop(reader);
    let served = stores.download(&small, "a.txt", &request).await.unwrap();
    let received = served.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(received.as_ref(), b"a");
}

/// 额度只够一个大对象的稳态（一段 8 MiB）时，第二个大对象下载在响应头之前得到 `Busy`，不会先发 200 再在第二段断开；
/// 第一个下载照常读完，首段读完后归还的差额不影响后续段。
#[tokio::test]
async fn a_large_download_is_admitted_only_with_budget_for_a_full_chunk() {
    let stores = ObjectStores::memory().with_read_buffer_bytes(12 * MIB as u64);
    let path = Path::from("exports/video.mp4");
    let body = content(20 * MIB);
    stores.put(&path, body.clone()).await.unwrap();
    let request = HeaderMap::new();
    let first = stores.inline(&path, "video/mp4", &request).await.unwrap();
    let refused = stores.inline(&path, "video/mp4", &request).await;
    assert!(
        matches!(refused, Err(ObjectStoreError::Busy)),
        "{refused:?}"
    );
    let received = first.into_body().collect().await.unwrap().to_bytes();
    assert!(
        received.as_ref() == body.as_slice(),
        "the body is not the object"
    );
}

fn loaded(overrides: &[(&str, serde_json::Value)]) -> kxed_core::ConfigRepository {
    let mut loader = ConfigLoader::testing();
    for (path, value) in overrides {
        loader = loader.with_override(path, value.clone()).unwrap();
    }
    loader.load().unwrap()
}

/// 缺省 256 MiB；`.env` 的 `KXED__OBJECT_STORE__READ_BUFFER_BYTES` 覆盖 `config/object_store.toml`，同一文件里的 `[s3]` 照常归 `S3Settings`。
#[test]
fn the_read_buffer_key_defaults_to_256_mib_and_the_environment_overrides_the_file() {
    let defaults = loaded(&[]).config::<ObjectStoreSettings>().unwrap();
    assert_eq!(defaults.read_buffer_bytes, 256 * MIB as u64);
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/object_store.toml"),
        "read_buffer_bytes = 2097152\n\n[s3]\nbucket = \"media\"\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join(".env"),
        "KXED__OBJECT_STORE__READ_BUFFER_BYTES=4194304\n",
    )
    .unwrap();
    let loader = || ConfigLoader::testing().root(root.path()).read_files(true);
    let file = loader().load().unwrap();
    let settings = file.config::<ObjectStoreSettings>().unwrap();
    assert_eq!(settings.read_buffer_bytes, 2 * MIB as u64);
    assert_eq!(file.config::<S3Settings>().unwrap().bucket, "media");
    let env = loader().read_dotenv(true).load().unwrap();
    let settings = env.config::<ObjectStoreSettings>().unwrap();
    assert_eq!(settings.read_buffer_bytes, 4 * MIB as u64);
}

/// 越界与拼错的键在 `config check` 预检与 start 里给出同一条配置错误，local 与 s3 两种后端都一样。
#[tokio::test]
async fn an_out_of_range_read_buffer_fails_the_config_check_and_the_start_alike() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("objects").display().to_string();
    let backends = [
        ("object_store.local.root", serde_json::json!(root)),
        ("object_store.s3.bucket", serde_json::json!("media")),
    ];
    let cases = [
        (
            "object_store.read_buffer_bytes",
            serde_json::json!(MIB - 1),
            "read_buffer_bytes must be between",
        ),
        (
            "object_store.read_buffer_bytes",
            serde_json::json!(4096_u64 * MIB as u64 + 1),
            "read_buffer_bytes must be between",
        ),
        (
            "object_store.read_bufer_bytes",
            serde_json::json!(MIB),
            "read_bufer_bytes",
        ),
    ];
    for backend in &backends {
        for (key, value, expected) in &cases {
            let overrides = [backend.clone(), (*key, value.clone())];
            let probe = ProcessLocalProbe::new(loaded(&overrides), Vec::new());
            let checked = ObjectStorePlugin::new()
                .check_config(&probe)
                .expect_err("the config check rejects it")
                .to_string();
            assert!(checked.contains(expected), "{checked}");
            let mut harness = PluginHarness::new();
            for (path, value) in &overrides {
                harness = harness.config_override(path, value.clone());
            }
            let error = harness
                .plugin(ObjectStorePlugin::new())
                .boot()
                .await
                .err()
                .expect("the start rejects it");
            assert!(error.to_string().contains(expected), "{error}");
            assert!(error.is_configuration(), "{error}");
        }
    }
}

/// 配置的额度落在 plugin 发布的句柄上：1 MiB 时一个 2 MiB 对象的下载占满额度，第二个在响应头之前得到 503。
#[tokio::test]
async fn the_configured_read_buffer_bounds_the_published_handle() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("objects").display().to_string();
    let mut running = PluginHarness::new()
        .config_override("object_store.local.root", root)
        .config_override("object_store.read_buffer_bytes", MIB as u64)
        .plugin(ObjectStorePlugin::new())
        .boot()
        .await
        .unwrap();
    let stores = running.state::<ObjectStores>().unwrap();
    let path = Path::from("exports/report.bin");
    stores.put(&path, content(2 * MIB)).await.unwrap();
    let request = HeaderMap::new();
    let first = stores
        .download(&path, "report.bin", &request)
        .await
        .unwrap();
    let refused = stores.download(&path, "report.bin", &request).await;
    assert!(
        matches!(refused, Err(ObjectStoreError::Busy)),
        "{refused:?}"
    );
    drop(first);
    running.shutdown().await.unwrap();
}
