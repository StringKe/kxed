use super::{fetch, harness, required, SERIAL};
use kxed_core::testing::PluginHarness;
use kxed_core::AppCtx;
use kxed_plugins::object_store::object_store::signer::Method;
use kxed_plugins::object_store::{
    AppCtxObjectStore, ObjectPath as Path, ObjectStoreError, MAX_LIST_PAGE,
};
use std::time::Duration;

const PREFIX: &str = "kxed-test/object-store/disks";

/// 具名 disk 与缺省存储连同一个 bucket，key 放在 `prefix` 之下。
pub(super) fn disk_on_the_bucket(
    harness: PluginHarness,
    disk: &str,
    bucket: &str,
    prefix: &str,
) -> PluginHarness {
    let endpoint = required("KXED_TEST_S3_ENDPOINT");
    let key = |name: &str| format!("object_store.disks.{disk}.{name}");
    harness
        .config_override(&key("prefix"), prefix)
        .config_override(&key("s3.endpoint"), endpoint.as_str())
        .config_override(&key("s3.bucket"), bucket)
        .config_override(
            &key("s3.access_key_id"),
            required("KXED_TEST_S3_ACCESS_KEY_ID"),
        )
        .config_override(
            &key("s3.secret_access_key"),
            required("KXED_TEST_S3_SECRET_ACCESS_KEY"),
        )
        .config_override(&key("s3.allow_http"), endpoint.starts_with("http://"))
}

fn contains(body: &[u8], expected: &[u8]) -> bool {
    body.windows(expected.len())
        .any(|window| window == expected)
}

/// `archive` 写入的对象在缺省存储里位于前缀之下，签出的 URL 指向带前缀的 key；同一前缀上的只读 disk `mirror` 读得到、写不进。
#[tokio::test]
#[ignore = "needs an S3-compatible endpoint: set KXED_TEST_S3_ENDPOINT and its credentials"]
async fn named_disks_share_the_bucket_under_a_prefix_and_the_read_only_one_refuses_writes() {
    let _serial = SERIAL.lock().await;
    let bucket = required("KXED_TEST_S3_BUCKET");
    let mut configured = harness(bucket.clone());
    for disk in ["archive", "mirror"] {
        configured = disk_on_the_bucket(configured, disk, &bucket, PREFIX);
    }
    let mut running = configured
        .config_override("object_store.disks.mirror.read_only", true)
        .boot()
        .await
        .expect("every disk passes the readiness probe");
    let ctx = AppCtx::new(running.app_state());
    let archive = ctx.object_store_of("archive").unwrap();
    let mirror = ctx.object_store_of("mirror").unwrap();
    let default = ctx.object_store().unwrap();
    let key = Path::from("report.txt");
    let full = Path::from(format!("{PREFIX}/report.txt"));

    archive.put(&key, "kxed").await.unwrap();
    assert_eq!(default.get(&full).await.unwrap().as_ref(), b"kxed");
    assert_eq!(mirror.get(&key).await.unwrap().as_ref(), b"kxed");
    let page = archive.list(None, None, MAX_LIST_PAGE).await.unwrap();
    assert!(
        page.objects.iter().any(|meta| meta.location == key),
        "{page:?}"
    );

    let ttl = Duration::from_secs(300);
    for disk in [&archive, &mirror] {
        let url = disk.signed_url(Method::GET, &key, ttl).await.unwrap();
        assert!(url.path().contains(PREFIX), "{url}");
        let (status, body) = fetch(&url).await;
        assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
        assert!(contains(&body, b"kxed"));
    }
    let refusals = [
        mirror.put(&key, "x").await.map(drop),
        mirror.delete(&key).await,
        mirror.signed_url(Method::PUT, &key, ttl).await.map(drop),
    ];
    for refused in refusals {
        let error = refused.unwrap_err();
        assert!(matches!(error, ObjectStoreError::ReadOnly), "{error:?}");
    }

    archive.delete(&key).await.unwrap();
    assert!(!default.exists(&full).await.unwrap());
    running.shutdown().await.unwrap();
}
