//! `kxed-client-core` 核心单测：A/B 槽热更、CAS 增量差量、Ed25519 + SHA-256 校验、min_runtime 门控、单调 sequence 吊销、超时回滚、packs LRU GC、凭据拒明文与子应用 ACL。

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
#[cfg(not(any(target_os = "macos", target_os = "ios", windows)))]
use kxed_client_core::credentials::Keychain;
use kxed_client_core::ota::{
    sha256_hex, AssetEntry, AssetManifest, BundleFetcher, BundleManifest, BundlePackage,
    OriginCacheClearer, OtaConfig, OtaError, OtaManager, SignedRevocations, Slot, UpdateOutcome,
};
use kxed_client_core::subapp::{
    HostConfirmation, PackAcl, SafeAreaInsets, SubAppBridgeScript, SubAppHandler, SubAppRouter,
};
use kxed_core::AppErr;
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::io::Write;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::TempDir;

struct TestKeypair {
    pair: Ed25519KeyPair,
    pub_b64: String,
}

impl TestKeypair {
    fn generate() -> Self {
        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
        let pair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let pub_b64 = BASE64.encode(pair.public_key().as_ref());
        Self { pair, pub_b64 }
    }

    fn sign_b64(&self, payload: &[u8]) -> String {
        BASE64.encode(self.pair.sign(payload).as_ref())
    }
}

struct MockFetcher {
    blobs: Mutex<HashMap<String, Vec<u8>>>,
    fetched_urls: Mutex<Vec<String>>,
}

impl MockFetcher {
    fn new() -> Self {
        Self {
            blobs: Mutex::new(HashMap::new()),
            fetched_urls: Mutex::new(Vec::new()),
        }
    }

    fn insert(&self, url: &str, bytes: Vec<u8>) {
        self.blobs.lock().unwrap().insert(url.to_owned(), bytes);
    }

    fn fetched(&self) -> Vec<String> {
        self.fetched_urls.lock().unwrap().clone()
    }
}

impl BundleFetcher for MockFetcher {
    fn fetch_bytes<'a>(
        &'a self,
        url: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>, OtaError>> + Send + 'a>> {
        Box::pin(async move {
            self.fetched_urls.lock().unwrap().push(url.to_owned());
            self.blobs
                .lock()
                .unwrap()
                .get(url)
                .cloned()
                .ok_or_else(|| OtaError::Fetch(format!("404 {url}")))
        })
    }
}

#[derive(Default)]
struct SpyCacheClearer {
    cleared_origins: Mutex<Vec<String>>,
}

impl OriginCacheClearer for SpyCacheClearer {
    fn clear_origin_http_cache(&self, origin: &str) -> Result<(), OtaError> {
        self.cleared_origins.lock().unwrap().push(origin.to_owned());
        Ok(())
    }
}

fn make_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut buf = Vec::new();
    {
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(&mut buf));
        let options = zip::write::SimpleFileOptions::default();
        for (name, data) in files {
            writer.start_file(*name, options).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap();
    }
    buf
}

/// 服务端 `revocations.json` 响应体与 `revocations.json.sig` 的内容。
fn revocations(app_id: &str, seq: u64, kp: &TestKeypair) -> (Vec<u8>, String) {
    let bytes = serde_json::to_vec(&json!({
        "app_id": app_id,
        "sequence": seq,
        "revoked_keys": [],
        "revoked_packages": [],
        "updated_at_ms": 1000,
    }))
    .unwrap();
    let sig = kp.sign_b64(&bytes);
    (bytes, sig)
}

fn signed(rev: &(Vec<u8>, String)) -> Option<SignedRevocations<'_>> {
    Some(SignedRevocations {
        bytes: &rev.0,
        signature_base64: &rev.1,
    })
}

/// 服务端 `pack.json`（camelCase）与 `pack.json.sig`。
fn signed_pack(kp: &TestKeypair, id: &str, zip: &[u8]) -> (Vec<u8>, String) {
    let bytes = serde_json::to_vec(&json!({
        "id": id,
        "version": "1.0.0",
        "build": 1,
        "minShellBuild": 0,
        "url": format!("assets/{id}.zip"),
        "sha256": sha256_hex(zip),
        "size": zip.len(),
        "entry": "entry.js",
        "permissions": ["storage.scoped"],
        "publishedAt": 1,
    }))
    .unwrap();
    let sig = kp.sign_b64(&bytes);
    (bytes, sig)
}

#[tokio::test]
async fn ota_ab_slots_incremental_cas_rollback_and_anti_replay() {
    let dir = TempDir::new().unwrap();
    let kp = TestKeypair::generate();
    let cfg = OtaConfig::new("dev.kxed.app", "1.2.0", &kp.pub_b64);
    let mgr = OtaManager::open(dir.path(), cfg).unwrap();

    let mut fallback = BTreeMap::new();
    fallback.insert("index.html".to_owned(), b"<html>builtin</html>".to_vec());
    mgr.set_builtin_fallback(fallback).unwrap();
    assert_eq!(
        mgr.resolve_asset("/").unwrap().unwrap().bytes,
        b"<html>builtin</html>"
    );

    let big_logo = b"BIG_SHARED_PNG_BYTES_123456".to_vec();
    let zip1 = make_zip(&[
        ("index.html", b"<html>v1</html>"),
        ("assets/logo.png", &big_logo),
    ]);
    let manifest1 = BundleManifest {
        version: "1.0.0".to_owned(),
        build: 1,
        notes: None,
        package: Some(BundlePackage {
            url: "https://cdn/b1.zip".to_owned(),
            sha256: sha256_hex(&zip1),
            size: zip1.len() as u64,
            build: 1,
            min_runtime: "1.0.0".to_owned(),
            release_key_id: Some("k1".to_owned()),
        }),
        platforms: BTreeMap::new(),
        published_at: 1,
    };
    let m1_bytes = serde_json::to_vec(&manifest1).unwrap();
    let m1_sig = kp.sign_b64(&m1_bytes);
    let fetcher = MockFetcher::new();
    fetcher.insert("https://cdn/b1.zip", zip1);

    let rev1 = revocations("dev.kxed.app", 10, &kp);
    assert_eq!(
        mgr.check_and_stage(&m1_bytes, &m1_sig, signed(&rev1), &fetcher)
            .await
            .unwrap(),
        UpdateOutcome::Staged {
            slot: Slot::A,
            build: 1
        }
    );
    let clearer = SpyCacheClearer::default();
    assert_eq!(mgr.activate_staged(Some(&clearer)).unwrap(), Slot::A);
    assert_eq!(clearer.cleared_origins.lock().unwrap().len(), 1);
    assert!(clearer.policy().preserve_cookies);
    assert!(clearer.policy().preserve_keychain);
    mgr.notify_ready().unwrap();
    assert_eq!(
        mgr.resolve_asset("/index.html").unwrap().unwrap().bytes,
        b"<html>v1</html>"
    );

    // 防重放：sequence 回退直接拒绝
    let replayed = revocations("dev.kxed.app", 9, &kp);
    assert!(matches!(
        mgr.apply_revocations(signed(&replayed)),
        Err(OtaError::ReplayedRevocation {
            incoming: 9,
            current: 10
        })
    ));

    // min_runtime 门控：runtime 1.2.0 < min_runtime 2.0.0 严禁下载或应用
    let manifest_too_new = BundleManifest {
        version: "2.0.0".to_owned(),
        build: 2,
        notes: None,
        package: Some(BundlePackage {
            url: "https://cdn/b2-never-fetched.zip".to_owned(),
            sha256: "00".repeat(32),
            size: 10,
            build: 2,
            min_runtime: "2.0.0".to_owned(),
            release_key_id: None,
        }),
        platforms: BTreeMap::new(),
        published_at: 2,
    };
    let m_new_bytes = serde_json::to_vec(&manifest_too_new).unwrap();
    let m_new_sig = kp.sign_b64(&m_new_bytes);
    assert!(matches!(
        mgr.check_and_stage(&m_new_bytes, &m_new_sig, signed(&rev1), &fetcher)
            .await
            .unwrap(),
        UpdateOutcome::RuntimeUpdateRequired { required, .. } if required == "2.0.0"
    ));

    // CAS 增量热更到 Slot B：共享 big_logo 零重复下载
    let new_html = b"<html>v2</html>".to_vec();
    let asset_manifest = AssetManifest {
        build: Some(2),
        files: vec![
            AssetEntry {
                path: "index.html".to_owned(),
                sha256: sha256_hex(&new_html),
                size_bytes: new_html.len() as u64,
            },
            AssetEntry {
                path: "assets/logo.png".to_owned(),
                sha256: sha256_hex(&big_logo),
                size_bytes: big_logo.len() as u64,
            },
        ],
    };
    let pkg2 = BundlePackage {
        url: "https://cdn/b2.zip".to_owned(),
        sha256: "ab".repeat(32),
        size: 100,
        build: 2,
        min_runtime: "1.0.0".to_owned(),
        release_key_id: Some("k1".to_owned()),
    };
    let inc_fetcher = MockFetcher::new();
    inc_fetcher.insert("https://cdn/assets/index.html", new_html);
    assert_eq!(
        mgr.stage_incremental(
            &pkg2,
            "1.1.0",
            &asset_manifest,
            signed(&rev1),
            &inc_fetcher,
            "https://cdn/assets"
        )
        .await
        .unwrap(),
        UpdateOutcome::Staged {
            slot: Slot::B,
            build: 2
        }
    );
    assert_eq!(
        inc_fetcher.fetched(),
        vec!["https://cdn/assets/index.html".to_owned()],
        "shared CAS logo must not be re-downloaded"
    );

    // 激活 Slot B 后模拟超时未调用 notifyReady() -> 自动回滚 Slot A 并拉黑 build 2
    assert_eq!(mgr.activate_staged(Some(&clearer)).unwrap(), Slot::B);
    let since = mgr.state().pending_since_ms.unwrap();
    let rolled = mgr
        .check_confirm_timeout(since + 20_000, Some(&clearer))
        .unwrap();
    assert_eq!(rolled, Some(2));
    assert_eq!(mgr.state().active_slot, Some(Slot::A));
    assert!(mgr.state().bad_builds.contains(&2));
    assert_eq!(
        mgr.resolve_asset("/").unwrap().unwrap().bytes,
        b"<html>v1</html>"
    );
}

#[test]
fn packs_lru_quota_gc_and_sw_js_rejection() {
    let dir = TempDir::new().unwrap();
    let kp = TestKeypair::generate();
    let mut cfg = OtaConfig::new("dev.kxed.app", "1.0.0", &kp.pub_b64);
    cfg.pack_quota_bytes = 64;
    let mgr = OtaManager::open(dir.path(), cfg).unwrap();

    // sw.js 严禁进入原生热更包
    let bad_zip = make_zip(&[("index.html", b"hi"), ("sw.js", b"self.skipWaiting()")]);
    assert!(matches!(
        kxed_client_core::ota::unpack_zip_entries(&bad_zip),
        Err(OtaError::ForbiddenAsset(p)) if p == "sw.js"
    ));

    let rev = revocations("dev.kxed.app", 1, &kp);
    let p1_bytes = make_zip(&[("entry.js", &[1u8; 40])]);
    let (p1_json, p1_sig) = signed_pack(&kp, "pack-old", &p1_bytes);
    mgr.install_pack_zip(&p1_json, &p1_sig, &p1_bytes, signed(&rev), false)
        .unwrap();
    std::thread::sleep(Duration::from_millis(5));

    let p2_bytes = make_zip(&[("entry.js", &[2u8; 40])]);
    let (p2_json, p2_sig) = signed_pack(&kp, "pack-new", &p2_bytes);
    mgr.install_pack_zip(&p2_json, &p2_sig, &p2_bytes, signed(&rev), false)
        .unwrap();

    let state = mgr.state();
    assert!(!state.packs.contains_key("pack-old"), "LRU pack evicted");
    assert!(state.packs.contains_key("pack-new"), "recent pack kept");
}

struct StubSubHandler;
impl SubAppHandler for StubSubHandler {
    fn handle<'a>(
        &'a self,
        _app_id: &'a str,
        procedure: &'a str,
        input: Value,
    ) -> Pin<Box<dyn Future<Output = Result<Value, AppErr>> + Send + 'a>> {
        Box::pin(async move { Ok(json!({ "proc": procedure, "input": input })) })
    }
}

struct DenyConfirm;
impl HostConfirmation for DenyConfirm {
    fn confirm<'a>(
        &'a self,
        _app_id: &'a str,
        _capability: &'a str,
        _input: &'a Value,
    ) -> Pin<Box<dyn Future<Output = Result<bool, AppErr>> + Send + 'a>> {
        Box::pin(async { Ok(false) })
    }
}

#[tokio::test]
async fn subapp_acl_blocks_host_rpc_and_generates_frozen_bridge() {
    let pack_json = br#"{
      "id": "game.wingo",
      "version": "1.0.0",
      "minShellBuild": 1,
      "sha256": "abc",
      "entry": "index.html",
      "permissions": ["auth.profile_readonly", "payment.request"],
      "connectSrc": ["https://game.example.com"]
    }"#;
    let acl = PackAcl::from_pack_json(pack_json).unwrap();
    let script = SubAppBridgeScript::generate(
        acl.metadata(),
        &SafeAreaInsets {
            top: 44,
            right: 0,
            bottom: 34,
            left: 0,
        },
        "function(m){window.ipc.postMessage(JSON.stringify(m));}",
    );
    assert!(script.contains("Object.freeze"));
    assert!(script.contains("writable: false"));
    assert!(script.contains("configurable: false"));
    assert!(script.contains("$kxedSubApp"));

    let mut router =
        SubAppRouter::new(Arc::new(StubSubHandler)).with_confirmation(Arc::new(DenyConfirm));
    router.register_pack(acl);

    // 放行已授权只读能力
    let ok = router
        .call("game.wingo", "sub.profile.get", Value::Null)
        .await
        .unwrap();
    assert_eq!(ok.capability, "auth.profile_readonly");

    // 严禁调用宿主全量 kxed_rpc
    let host_err = router
        .call("game.wingo", "kxed_rpc", Value::Null)
        .await
        .unwrap_err();
    assert_eq!(host_err.code(), Some("subapp_host_rpc_forbidden"));

    // 未声明能力拒绝
    let acl_err = router
        .call("game.wingo", "sub.storage.set", json!({}))
        .await
        .unwrap_err();
    assert_eq!(acl_err.code(), Some("capability_denied"));

    // 高危支付能力必须过宿主确认
    let pay_err = router
        .call("game.wingo", "sub.payment.request", json!({"amount": 10}))
        .await
        .unwrap_err();
    assert_eq!(pay_err.code(), Some("user_denied"));
}

#[cfg(not(any(target_os = "macos", target_os = "ios", windows)))]
#[test]
fn unavailable_keychain_refuses_plaintext_fallback() {
    let err = Keychain::system("dev.kxed.test").unwrap_err();
    assert_eq!(err.code(), Some("authentication_unavailable"));
}
