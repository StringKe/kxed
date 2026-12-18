//! `kxed-tauri` 热更新与子应用容器集成测试：`kxed-app://` A/B 槽热更与回滚、切槽仅清 Origin HTTP 缓存、底座投影与子应用 ACL 容器。

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use http::StatusCode;
use kxed_client_core::ota::{
    sha256_hex, BundleFetcher, BundleManifest, BundlePackage, OtaConfig, OtaError, OtaManager,
    SignedRevocations, Slot, UpdateOutcome,
};
use kxed_client_core::subapp::{
    HostConfirmation, PackAcl, SafeAreaInsets, SubAppHandler, SubAppRouter,
};
use kxed_core::AppErr;
use kxed_tauri::ota::{serve_ota_request, serve_ota_uri};
use kxed_tauri::subapp::prepare_subapp_launch;
use kxed_tauri::{
    check_subapp_acl, consume_runtime_update_projection, TauriOriginCacheClearer, TauriSubAppState,
};
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::io::Write;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use tauri::test::{mock_context, noop_assets, MockRuntime};
use tempfile::TempDir;

struct StaticFetcher(HashMap<String, Vec<u8>>);

impl BundleFetcher for StaticFetcher {
    fn fetch_bytes<'a>(
        &'a self,
        url: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>, OtaError>> + Send + 'a>> {
        Box::pin(async move {
            self.0
                .get(url)
                .cloned()
                .ok_or_else(|| OtaError::Fetch(format!("missing {url}")))
        })
    }
}

fn zip_bytes(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut buf = Vec::new();
    {
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(&mut buf));
        let opt = zip::write::SimpleFileOptions::default();
        for (name, data) in files {
            writer.start_file(*name, opt).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap();
    }
    buf
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn kxed_app_protocol_serves_ab_slots_clears_origin_cache_only_and_rolls_back() {
    let dir = TempDir::new().unwrap();
    let rng = SystemRandom::new();
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
    let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
    let pub_b64 = BASE64.encode(kp.public_key().as_ref());

    let cfg = OtaConfig::new("dev.kxed.app", "1.0.0", &pub_b64);
    let ota = Arc::new(OtaManager::open(dir.path(), cfg).unwrap());
    let mut builtin = BTreeMap::new();
    builtin.insert("index.html".to_owned(), b"<html>builtin</html>".to_vec());
    ota.set_builtin_fallback(builtin).unwrap();

    let z1 = zip_bytes(&[("index.html", b"<html>slot-a-v1</html>")]);
    let m1 = BundleManifest {
        version: "1.0.1".to_owned(),
        build: 1,
        notes: None,
        package: Some(BundlePackage {
            url: "https://cdn/v1.zip".to_owned(),
            sha256: sha256_hex(&z1),
            size: z1.len() as u64,
            build: 1,
            min_runtime: "1.0.0".to_owned(),
            release_key_id: Some("k1".to_owned()),
        }),
        platforms: BTreeMap::new(),
        published_at: 1,
    };
    let m1_bytes = serde_json::to_vec(&m1).unwrap();
    let m1_sig = BASE64.encode(kp.sign(&m1_bytes).as_ref());
    let fetcher = StaticFetcher(HashMap::from([("https://cdn/v1.zip".to_owned(), z1)]));
    // 与服务端 `revocations.json` 一致的 snake_case 响应体及其分离签名。
    let rev_bytes = serde_json::to_vec(&json!({
        "app_id": "dev.kxed.app",
        "sequence": 1,
        "revoked_keys": [],
        "revoked_packages": [],
        "updated_at_ms": 1,
    }))
    .unwrap();
    let rev_sig = BASE64.encode(kp.sign(&rev_bytes).as_ref());
    let rev = SignedRevocations {
        bytes: &rev_bytes,
        signature_base64: &rev_sig,
    };

    assert_eq!(
        ota.check_and_stage(&m1_bytes, &m1_sig, Some(rev), &fetcher)
            .await
            .unwrap(),
        UpdateOutcome::Staged {
            slot: Slot::A,
            build: 1
        }
    );
    let clearer = TauriOriginCacheClearer::<MockRuntime>::new(None);
    ota.activate_staged(Some(&clearer)).unwrap();
    assert_eq!(clearer.cleared_origins(), vec!["kxed-app://localhost"]);
    ota.notify_ready().unwrap();

    let resp = serve_ota_request(&ota, "/index.html");
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.body(), b"<html>slot-a-v1</html>");
    assert_eq!(resp.headers().get("cache-control").unwrap(), "no-store");
    assert!(resp.headers().get("content-security-policy").is_some());
    assert_eq!(
        serve_ota_request(&ota, "/sw.js").status(),
        StatusCode::NOT_FOUND
    );

    // 模拟冷启未调用 notifyReady() 崩溃回滚
    let z2 = zip_bytes(&[("index.html", b"<html>bad-v2</html>")]);
    let m2 = BundleManifest {
        version: "1.0.2".to_owned(),
        build: 2,
        notes: None,
        package: Some(BundlePackage {
            url: "https://cdn/v2.zip".to_owned(),
            sha256: sha256_hex(&z2),
            size: z2.len() as u64,
            build: 2,
            min_runtime: "1.0.0".to_owned(),
            release_key_id: Some("k1".to_owned()),
        }),
        platforms: BTreeMap::new(),
        published_at: 2,
    };
    let m2_bytes = serde_json::to_vec(&m2).unwrap();
    let m2_sig = BASE64.encode(kp.sign(&m2_bytes).as_ref());
    let fetcher2 = StaticFetcher(HashMap::from([("https://cdn/v2.zip".to_owned(), z2)]));
    ota.check_and_stage(&m2_bytes, &m2_sig, Some(rev), &fetcher2)
        .await
        .unwrap();
    ota.activate_staged(Some(&clearer)).unwrap();
    assert_eq!(ota.on_startup(Some(&clearer)).unwrap(), Some(2));
    assert_eq!(
        serve_ota_request(&ota, "/index.html").body(),
        b"<html>slot-a-v1</html>"
    );

    // 消费底座更新投影 JSON
    let runtime_url = "https://cdn/Kxed_1.2.0_aarch64.dmg";
    let canonical = format!("1.2.0:macos-aarch64:{runtime_url}");
    let sig = BASE64.encode(kp.sign(canonical.as_bytes()).as_ref());
    let proj = json!({
        "version": "1.2.0",
        "platforms": {
            "macos-aarch64": { "url": runtime_url, "signature": sig }
        }
    });
    let consumed = consume_runtime_update_projection(
        &serde_json::to_vec(&proj).unwrap(),
        "macos-aarch64",
        Some(&pub_b64),
    )
    .unwrap()
    .unwrap();
    assert_eq!(consumed.0, "1.2.0");
    assert_eq!(consumed.1.url, runtime_url);
}

struct SubEcho;
impl SubAppHandler for SubEcho {
    fn handle<'a>(
        &'a self,
        _app_id: &'a str,
        procedure: &'a str,
        input: Value,
    ) -> Pin<Box<dyn Future<Output = Result<Value, AppErr>> + Send + 'a>> {
        Box::pin(async move { Ok(json!({ "procedure": procedure, "input": input })) })
    }
}

struct ApproveConfirm(Mutex<Vec<String>>);
impl HostConfirmation for ApproveConfirm {
    fn confirm<'a>(
        &'a self,
        app_id: &'a str,
        capability: &'a str,
        _input: &'a Value,
    ) -> Pin<Box<dyn Future<Output = Result<bool, AppErr>> + Send + 'a>> {
        let entry = format!("{app_id}:{capability}");
        Box::pin(async move {
            self.0.lock().unwrap().push(entry);
            Ok(true)
        })
    }
}

#[tokio::test]
async fn tauri_subapp_container_enforces_acl_and_window_isolation() {
    let mut context = mock_context::<MockRuntime, _>(noop_assets());
    check_subapp_acl(&mut context, "subapp-game.wingo").unwrap();

    let acl = PackAcl::from_pack_json(
        br#"{"id":"game.wingo","version":"1.0.0","minShellBuild":1,"sha256":"abc","permissions":["auth.profile_readonly","payment.request"]}"#,
    )
    .unwrap();
    let confirm = Arc::new(ApproveConfirm(Mutex::new(Vec::new())));
    let mut router = SubAppRouter::new(Arc::new(SubEcho)).with_confirmation(confirm.clone());
    router.register_pack(acl);

    let spec = prepare_subapp_launch(&router, "game.wingo", &SafeAreaInsets::default()).unwrap();
    assert_eq!(spec.label, "subapp-game.wingo");
    assert!(spec.init_script.contains("Object.freeze"));
    assert!(spec.init_script.contains("$kxedSubApp"));

    let state = TauriSubAppState::new(router);
    // 跨窗口冒充必须拒绝
    let cross_err = state
        .call_from_webview("subapp-other", "game.wingo", "sub.profile.get", Value::Null)
        .await
        .unwrap_err();
    assert_eq!(cross_err.code(), Some("subapp_label_mismatch"));

    // 正常路由并触发宿主支付确认
    let res = state
        .call_from_webview(
            "subapp-game.wingo",
            "game.wingo",
            "sub.payment.request",
            json!({"cents": 500}),
        )
        .await
        .unwrap();
    assert_eq!(res["procedure"], "sub.payment.request");
    assert_eq!(
        *confirm.0.lock().unwrap(),
        vec!["game.wingo:payment.request"]
    );

    // 校验 kxed-app:// URI 协议级别的宿主/子应用跨 Origin 隔离
    let dir = TempDir::new().unwrap();
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
    let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
    let pub_b64 = BASE64.encode(kp.public_key().as_ref());
    let cfg = OtaConfig::new("dev.kxed.app", "1.0.0", &pub_b64);
    let ota = OtaManager::open(dir.path(), cfg).unwrap();
    let mut builtin = BTreeMap::new();
    builtin.insert("index.html".to_owned(), b"<html>host</html>".to_vec());
    ota.set_builtin_fallback(builtin).unwrap();

    let sub_zip = zip_bytes(&[("index.html", b"<html>subapp</html>")]);
    let pack = kxed_client_core::ota::PackManifest {
        id: "game.wingo".to_owned(),
        version: "1.0.0".to_owned(),
        min_shell_build: 0,
        sha256: sha256_hex(&sub_zip),
        size_bytes: sub_zip.len() as u64,
        release_key_id: None,
        entry: Some("index.html".to_owned()),
        permissions: vec![],
        connect_src: vec![],
        assets: vec![],
    };
    let pack_json = serde_json::to_vec(&pack).unwrap();
    let pack_sig = BASE64.encode(kp.sign(&pack_json).as_ref());
    // 服务端尚未发布吊销表（404）。
    ota.install_pack_zip(&pack_json, &pack_sig, &sub_zip, None, false)
        .unwrap();

    let own_uri: http::Uri = "kxed-app://subapp-game.wingo/index.html".parse().unwrap();
    let host_uri: http::Uri = "kxed-app://localhost/index.html".parse().unwrap();
    assert_eq!(
        serve_ota_uri(&ota, "subapp-game.wingo", &own_uri).body(),
        b"<html>subapp</html>"
    );
    assert_eq!(
        serve_ota_uri(&ota, "subapp-game.wingo", &host_uri).status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        serve_ota_uri(&ota, "main", &own_uri).status(),
        StatusCode::FORBIDDEN
    );
}
