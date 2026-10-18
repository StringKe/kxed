//! 句柄的写缓冲额度：分片上传缓冲与在途的字节占额度，另一个上传在 `timeout` 内等不到额度时得到 `Busy`，转成 503；
//! 单独一个上传按整个额度封顶，不会等自己占着的额度。

use axum::http::StatusCode;
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::{AppErr, CallFailure, ConfigLoader};
use kxed_plugin_object_store::object_store::path::Path;
use kxed_plugin_object_store::{
    ObjectStoreClient, ObjectStoreConfig, ObjectStoreError, ObjectStorePlugin,
};
use std::time::Duration;

const MIB: usize = 1024 * 1024;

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

/// 额度只有 1 MiB 时，一个 20 MiB 的上传仍逐片写完：它占的额度按整个额度封顶，内容与写入的一致。
#[tokio::test]
async fn a_single_upload_larger_than_the_budget_still_completes() {
    let plugin = ObjectStorePlugin::memory().with_write_buffer_bytes(MIB as u64);
    let mut running = PluginHarness::new().plugin(plugin).boot().await.unwrap();
    let stores = running.state::<ObjectStoreClient>().unwrap();
    let path = Path::from("uploads/large.bin");
    let body = content(20 * MIB);
    let mut writer = stores.writer(&path).await.unwrap();
    for chunk in body.chunks(3 * MIB) {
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
