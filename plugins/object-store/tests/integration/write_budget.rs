//! 句柄的写缓冲额度：分片上传第一次写入时按峰值 40 MiB 一次取足，另一个上传在 `timeout` 内等不到额度时得到 `Busy`，转成 503；
//! 单独一个上传按整个额度封顶，不会等自己占着的额度。

use axum::http::StatusCode;
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::{AppErr, CallFailure, ConfigLoader};
use kxed_plugin_object_store::object_store::path::Path;
use kxed_plugin_object_store::{
    ObjectStoreClient, ObjectStoreConfig, ObjectStoreError, ObjectStorePlugin, S3Config,
};
use std::time::Duration;

const MIB: usize = 1024 * 1024;
/// 单个分片上传的峰值：4 片在途加 1 片缓冲，各 8 MiB。
const PEAK: usize = 40 * MIB;

fn content(len: usize) -> Vec<u8> {
    (0..len).map(|index| (index % 251) as u8).collect()
}

/// 第一个上传占满 1 MiB 额度时，第二个上传的写入在句柄的 `timeout` 内等不到额度，得到 `Busy`；第一个完成后第二个照常写完。
#[tokio::test]
async fn a_second_upload_without_write_budget_is_refused_until_the_first_finishes() {
    let client = ObjectStoreClient::memory().with_timeout(Duration::from_millis(200));
    let plugin = ObjectStorePlugin::with_stores(client).with_write_buffer_bytes(MIB as u64);
    let mut running = PluginHarness::new().plugin(plugin).boot().await.unwrap();
    let stores = running.state::<ObjectStoreClient>().unwrap();
    let (first, second) = (Path::from("uploads/a.bin"), Path::from("uploads/b.bin"));
    let mut holder = stores.writer(&first).await.unwrap();
    holder.write(content(MIB).into()).await.unwrap();
    let mut waiting = stores.writer(&second).await.unwrap();
    let error = waiting
        .write("b".into())
        .await
        .expect_err("the first upload holds the whole budget");
    assert!(matches!(error, ObjectStoreError::Busy), "{error:?}");
    assert_eq!(CallFailure::code(&error), "object_store_busy");
    let response = AppErr::from(error);
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    waiting.abort().await.unwrap();
    holder.finish().await.unwrap();
    let mut again = stores.writer(&second).await.unwrap();
    again.write("b".into()).await.unwrap();
    again.finish().await.unwrap();
    assert_eq!(stores.get(&second).await.unwrap().as_ref(), b"b");
    assert_eq!(stores.get(&first).await.unwrap().len(), MIB);
    running.shutdown().await.unwrap();
}

/// 额度是峰值的 2.5 倍、三个上传同时进行：前两个第一次写入时各取足一个峰值，第三个在 `timeout` 内等不到得到 `Busy`；
/// 前两个随后交替写满 40 MiB 都照常完成，不会各占一部分额度再互相等到超时。
#[tokio::test]
async fn uploads_beyond_budget_over_peak_are_refused_while_the_admitted_ones_complete() {
    let client = ObjectStoreClient::memory().with_timeout(Duration::from_millis(200));
    let plugin =
        ObjectStorePlugin::with_stores(client).with_write_buffer_bytes((PEAK * 5 / 2) as u64);
    let mut running = PluginHarness::new().plugin(plugin).boot().await.unwrap();
    let stores = running.state::<ObjectStoreClient>().unwrap();
    let paths = ["uploads/a.bin", "uploads/b.bin", "uploads/c.bin"].map(Path::from);
    let body = content(PEAK);
    let (head, rest) = body.split_at(MIB);
    let mut admitted = Vec::new();
    for path in &paths[..2] {
        let mut writer = stores.writer(path).await.unwrap();
        writer.write(head.to_vec().into()).await.unwrap();
        admitted.push(writer);
    }
    let mut refused = stores.writer(&paths[2]).await.unwrap();
    let error = refused
        .write(head.to_vec().into())
        .await
        .expect_err("two admitted uploads leave half a peak");
    assert!(matches!(error, ObjectStoreError::Busy), "{error:?}");
    assert_eq!(CallFailure::code(&error), "object_store_busy");
    refused.abort().await.unwrap();
    for chunk in rest.chunks(MIB) {
        for writer in &mut admitted {
            writer.write(chunk.to_vec().into()).await.unwrap();
        }
    }
    for (writer, path) in admitted.into_iter().zip(&paths) {
        writer.finish().await.unwrap();
        let stored = stores.get(path).await.unwrap();
        assert!(stored.as_ref() == body.as_slice(), "{path} differs");
    }
    assert!(!stores.exists(&paths[2]).await.unwrap());
    running.shutdown().await.unwrap();
}

/// 额度只有 1 MiB 时，一个 20 MiB 的上传仍逐片写完：它占的额度按整个额度封顶，一次交来超过一片的字节也照常拆片，内容与写入的一致。
#[tokio::test]
async fn a_single_upload_larger_than_the_budget_still_completes() {
    let plugin = ObjectStorePlugin::memory().with_write_buffer_bytes(MIB as u64);
    let mut running = PluginHarness::new().plugin(plugin).boot().await.unwrap();
    let stores = running.state::<ObjectStoreClient>().unwrap();
    let path = Path::from("uploads/large.bin");
    let body = content(20 * MIB);
    let mut writer = stores.writer(&path).await.unwrap();
    for chunk in body.chunks(12 * MIB) {
        writer.write(chunk.to_vec().into()).await.unwrap();
    }
    writer.finish().await.unwrap();
    let stored = stores.get(&path).await.unwrap();
    assert!(
        stored.as_ref() == body.as_slice(),
        "the object is not what was written"
    );
    running.shutdown().await.unwrap();
}

/// 已知内容不超过 10 MiB 的上传各占 10 MiB：额度 35 MiB 时同时进行 3 个（额度 ÷ 10 MiB 取整），第 4 个得到 `Busy`；
/// 写入超出声明的字节数时报错，不占用超出准入的内存。
#[tokio::test]
async fn uploads_with_a_known_size_are_admitted_by_that_size() {
    let client = ObjectStoreClient::memory().with_timeout(Duration::from_millis(200));
    let plugin = ObjectStorePlugin::with_stores(client).with_write_buffer_bytes((35 * MIB) as u64);
    let mut running = PluginHarness::new().plugin(plugin).boot().await.unwrap();
    let stores = running.state::<ObjectStoreClient>().unwrap();
    let size = 10 * MIB;
    let body = content(size);
    let paths = ["a", "b", "c", "d"].map(|name| Path::from(format!("uploads/{name}.bin")));
    let mut admitted = Vec::new();
    for path in &paths[..3] {
        let mut writer = stores.writer_bounded(path, size as u64).await.unwrap();
        writer.write(body[..MIB].to_vec().into()).await.unwrap();
        admitted.push(writer);
    }
    let mut refused = stores.writer_bounded(&paths[3], size as u64).await.unwrap();
    let error = refused
        .write(body[..MIB].to_vec().into())
        .await
        .expect_err("three 10 MiB uploads leave 5 MiB");
    assert!(matches!(error, ObjectStoreError::Busy), "{error:?}");
    refused.abort().await.unwrap();
    for (writer, path) in admitted.iter_mut().zip(&paths) {
        writer.write(body[MIB..].to_vec().into()).await.unwrap();
        assert!(!stores.exists(path).await.unwrap());
    }
    let over = admitted[0]
        .write("x".into())
        .await
        .expect_err("beyond the declared size");
    assert!(matches!(over, ObjectStoreError::Store(_)), "{over:?}");
    for (writer, path) in admitted.into_iter().zip(&paths) {
        writer.abort().await.unwrap();
        assert!(!stores.exists(path).await.unwrap());
    }
    running.shutdown().await.unwrap();
}

fn loaded(overrides: &[(&str, serde_json::Value)]) -> kxed_core::ConfigRepository {
    let mut loader = ConfigLoader::testing();
    for (path, value) in overrides {
        loader = loader.with_override(path, value.clone()).unwrap();
    }
    loader.load().unwrap()
}

/// 缺省 256 MiB；配置键与 `with_write_buffer_bytes(..)` 同一范围，越界时预检与 start 给出同一条配置错误。
#[tokio::test]
async fn the_write_buffer_key_and_builder_share_one_range() {
    let defaults = loaded(&[]).config::<ObjectStoreConfig>().unwrap();
    assert_eq!(defaults.write_buffer_bytes, 256 * MIB as u64);
    let expected = "write_buffer_bytes must be between";
    let key = (
        "object_store.write_buffer_bytes",
        serde_json::json!(MIB - 1),
    );
    let probe = ProcessLocalProbe::new(loaded(std::slice::from_ref(&key)), Vec::new());
    let checked = ObjectStorePlugin::memory()
        .check_config(&probe)
        .expect_err("the key is out of range");
    assert!(checked.to_string().contains(expected), "{checked}");
    let error = PluginHarness::new()
        .config_override(key.0, key.1)
        .plugin(ObjectStorePlugin::memory())
        .boot()
        .await
        .err()
        .expect("the start rejects the key");
    assert!(error.to_string().contains(expected), "{error}");
    assert!(error.is_configuration(), "{error}");
    let builder = || ObjectStorePlugin::memory().with_write_buffer_bytes(4096 * MIB as u64 + 1);
    let probe = ProcessLocalProbe::new(loaded(&[]), Vec::new());
    let checked = builder()
        .check_config(&probe)
        .expect_err("the builder is out of range");
    assert!(checked.to_string().contains(expected), "{checked}");
    let error = PluginHarness::new()
        .plugin(builder())
        .boot()
        .await
        .err()
        .expect("the start rejects the builder");
    assert!(error.to_string().contains(expected), "{error}");
}

/// `.env` 的 `KXED__OBJECT_STORE__WRITE_BUFFER_BYTES` 覆盖 `config/object_store.toml`，同一文件里的 `[s3]` 照常归 `S3Config`。
#[test]
fn the_environment_overrides_the_write_buffer_key_in_the_file() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/object_store.toml"),
        "write_buffer_bytes = 2097152\n\n[s3]\nbucket = \"media\"\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join(".env"),
        "KXED__OBJECT_STORE__WRITE_BUFFER_BYTES=4194304\n",
    )
    .unwrap();
    let loader = || ConfigLoader::testing().root(root.path()).read_files(true);
    let file = loader().load().unwrap();
    let settings = file.config::<ObjectStoreConfig>().unwrap();
    assert_eq!(settings.write_buffer_bytes, 2 * MIB as u64);
    assert_eq!(file.config::<S3Config>().unwrap().bucket, "media");
    let env = loader().read_dotenv(true).load().unwrap();
    let settings = env.config::<ObjectStoreConfig>().unwrap();
    assert_eq!(settings.write_buffer_bytes, 4 * MIB as u64);
}

/// 配置键为 `write_buffer` 字节时，第一个上传已经写入后，第二个上传的第一次写入是否在 `timeout` 内等不到额度。
async fn second_upload_is_busy(builder: Option<usize>, write_buffer: usize) -> bool {
    let client = ObjectStoreClient::memory().with_timeout(Duration::from_millis(200));
    let plugin = ObjectStorePlugin::with_stores(client);
    let plugin = match builder {
        Some(bytes) => plugin.with_write_buffer_bytes(bytes as u64),
        None => plugin,
    };
    let mut running = PluginHarness::new()
        .config_override("object_store.write_buffer_bytes", write_buffer as u64)
        .plugin(plugin)
        .boot()
        .await
        .unwrap();
    let stores = running.state::<ObjectStoreClient>().unwrap();
    let mut first = stores.writer(&Path::from("uploads/a.bin")).await.unwrap();
    first.write("a".into()).await.unwrap();
    let mut second = stores.writer(&Path::from("uploads/b.bin")).await.unwrap();
    let busy = matches!(second.write("b".into()).await, Err(ObjectStoreError::Busy));
    second.abort().await.unwrap();
    first.abort().await.unwrap();
    running.shutdown().await.unwrap();
    busy
}

/// 额度缺省取配置键，代码里的 `with_write_buffer_bytes(..)` 覆盖配置键：调小时第二个上传被拒，调大时照常准入。
#[tokio::test]
async fn the_write_buffer_key_is_the_default_and_the_builder_overrides_it() {
    let roomy = 3 * PEAK;
    assert!(
        second_upload_is_busy(None, MIB).await,
        "the key narrows the default"
    );
    assert!(
        !second_upload_is_busy(None, roomy).await,
        "the key widens the default"
    );
    assert!(
        second_upload_is_busy(Some(MIB), roomy).await,
        "the builder narrows the key"
    );
    assert!(
        !second_upload_is_busy(Some(roomy), MIB).await,
        "the builder widens the key"
    );
}
