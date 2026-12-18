//! OTA 吊销表与分包清单的信任边界：只认对响应体原始字节验过签的 `revocations.json` 与 `pack.json`。

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use kxed_client_core::ota::{
    sha256_hex, BundleFetcher, OtaConfig, OtaError, OtaManager, SignedRevocations, UpdateOutcome,
};
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde_json::{json, Value};
use std::future::Future;
use std::io::Write;
use std::path::Path;
use std::pin::Pin;
use std::sync::Mutex;
use tempfile::TempDir;

const APP_ID: &str = "dev.kxed.app";

struct TestKeypair {
    pair: Ed25519KeyPair,
    pub_b64: String,
}

impl TestKeypair {
    fn generate() -> Self {
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        let pair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let pub_b64 = BASE64.encode(pair.public_key().as_ref());
        Self { pair, pub_b64 }
    }

    fn sign_b64(&self, payload: &[u8]) -> String {
        BASE64.encode(self.pair.sign(payload).as_ref())
    }

    /// 服务端响应体与它的分离签名。
    fn signed_json(&self, value: &Value) -> (Vec<u8>, String) {
        let bytes = serde_json::to_vec(value).unwrap();
        let sig = self.sign_b64(&bytes);
        (bytes, sig)
    }
}

fn signed(pair: &(Vec<u8>, String)) -> Option<SignedRevocations<'_>> {
    Some(SignedRevocations {
        bytes: &pair.0,
        signature_base64: &pair.1,
    })
}

/// 与服务端 `RevocationList` 的序列化一致：snake_case，`revoked_packs` 为空时省略。
fn revocation_body(app_id: &str, sequence: u64) -> Value {
    json!({
        "app_id": app_id,
        "sequence": sequence,
        "revoked_keys": [],
        "revoked_packages": [],
        "updated_at_ms": 1000,
    })
}

fn open(dir: &Path, kp: &TestKeypair) -> OtaManager {
    OtaManager::open(dir, OtaConfig::new(APP_ID, "1.0.0", &kp.pub_b64)).unwrap()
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

/// 记录请求；`served` 为空时任何下载都视为意外。
#[derive(Default)]
struct RecordingFetcher {
    fetched: Mutex<Vec<String>>,
    served: Vec<u8>,
}

impl BundleFetcher for RecordingFetcher {
    fn fetch_bytes<'a>(
        &'a self,
        url: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>, OtaError>> + Send + 'a>> {
        Box::pin(async move {
            self.fetched.lock().unwrap().push(url.to_owned());
            if self.served.is_empty() {
                return Err(OtaError::Fetch(format!("unexpected fetch {url}")));
            }
            Ok(self.served.clone())
        })
    }
}

fn signed_latest(kp: &TestKeypair, sha256: &str, size: usize) -> (Vec<u8>, String) {
    kp.signed_json(&json!({
        "version": "1.0.1",
        "build": 2,
        "package": {
            "format": "web_bundle",
            "url": "assets/bundle-2.zip",
            "sha256": sha256,
            "size": size,
            "build": 2,
            "minRuntime": "1.0.0",
        },
        "publishedAt": 1,
    }))
}

#[test]
fn forged_or_foreign_revocation_lists_are_rejected_without_moving_the_sequence() {
    let dir = TempDir::new().unwrap();
    let kp = TestKeypair::generate();
    let mgr = open(dir.path(), &kp);

    // 攻击者自签一个极大序号：若被接受，之后所有吊销表都会被当成回退而拒绝。
    let attacker = TestKeypair::generate();
    let forged = attacker.signed_json(&revocation_body(APP_ID, u64::MAX));
    assert!(matches!(
        mgr.apply_revocations(signed(&forged)),
        Err(OtaError::Crypto(_))
    ));

    // 内嵌 `signature` 字段不算数：签名只对实际收到的字节验证。
    let genuine = kp.signed_json(&revocation_body(APP_ID, 2));
    let mut embedded = revocation_body(APP_ID, u64::MAX);
    embedded["signature"] = json!(genuine.1.clone());
    let embedded_bytes = serde_json::to_vec(&embedded).unwrap();
    assert!(matches!(
        mgr.apply_revocations(Some(SignedRevocations {
            bytes: &embedded_bytes,
            signature_base64: &genuine.1,
        })),
        Err(OtaError::Crypto(_))
    ));

    // 同一发布密钥签给另一个应用的吊销表不能拿来抬高本应用的序号。
    let foreign = kp.signed_json(&revocation_body("other.app", u64::MAX));
    assert!(matches!(
        mgr.apply_revocations(signed(&foreign)),
        Err(OtaError::RevocationAppMismatch { expected, actual })
            if expected == APP_ID && actual == "other.app"
    ));
    assert_eq!(mgr.state().verified_revocation_seq, None);

    let applied = mgr.apply_revocations(signed(&genuine)).unwrap();
    assert_eq!(applied.list.map(|list| list.sequence), Some(2));
    assert_eq!(mgr.state().verified_revocation_seq, Some(2));
}

#[test]
fn missing_revocation_list_is_accepted_only_before_one_was_recorded() {
    let dir = TempDir::new().unwrap();
    let kp = TestKeypair::generate();
    let mgr = open(dir.path(), &kp);

    let before = mgr.apply_revocations(None).unwrap();
    assert!(before.list.is_none());
    assert_eq!(mgr.state().verified_revocation_seq, None);

    mgr.apply_revocations(signed(&kp.signed_json(&revocation_body(APP_ID, 1))))
        .unwrap();
    assert!(matches!(
        mgr.apply_revocations(None),
        Err(OtaError::RevocationListMissing)
    ));

    // 记录跨重启保留：剥离吊销表不能靠重启绕过。
    drop(mgr);
    let reopened = open(dir.path(), &kp);
    assert!(matches!(
        reopened.apply_revocations(None),
        Err(OtaError::RevocationListMissing)
    ));
}

/// 旧版本状态文件里的 `last_revocation_seq: 0` 没有经过验签，不能算「见过吊销表」：
/// 服务端从未发布吊销表（404）时，全新状态和旧状态文件都要照常暂存更新。
#[tokio::test]
async fn fresh_or_legacy_state_stages_an_update_while_no_revocation_list_is_published() {
    let kp = TestKeypair::generate();
    let zip = make_zip(&[("index.html", b"<html>v2</html>")]);
    let latest = signed_latest(&kp, &sha256_hex(&zip), zip.len());

    let fresh = TempDir::new().unwrap();
    let legacy = TempDir::new().unwrap();
    let legacy_state =
        json!({ "bad_builds": [], "bad_shas": [], "packs": {}, "last_revocation_seq": 0 });
    std::fs::write(
        legacy.path().join("ota-state.json"),
        serde_json::to_vec(&legacy_state).unwrap(),
    )
    .unwrap();

    for dir in [&fresh, &legacy] {
        let mgr = open(dir.path(), &kp);
        assert_eq!(mgr.state().verified_revocation_seq, None);
        let fetcher = RecordingFetcher {
            served: zip.clone(),
            ..RecordingFetcher::default()
        };
        let outcome = mgr
            .check_and_stage(&latest.0, &latest.1, None, &fetcher)
            .await
            .unwrap();
        assert!(matches!(outcome, UpdateOutcome::Staged { build: 2, .. }));
    }
}

#[tokio::test]
async fn server_shaped_revocation_bytes_reject_the_candidate_before_download() {
    let dir = TempDir::new().unwrap();
    let kp = TestKeypair::generate();
    let mgr = open(dir.path(), &kp);

    let bundle_sha = "ab".repeat(32);
    let latest = signed_latest(&kp, &bundle_sha, 10);
    let mut body = revocation_body(APP_ID, 5);
    body["revoked_packages"] = json!([bundle_sha.to_uppercase()]);
    let revocations = kp.signed_json(&body);
    let fetcher = RecordingFetcher::default();

    let outcome = mgr
        .check_and_stage(&latest.0, &latest.1, signed(&revocations), &fetcher)
        .await
        .unwrap();
    assert_eq!(
        outcome,
        UpdateOutcome::Rejected {
            reason: "revoked".to_owned()
        }
    );
    assert!(fetcher.fetched.lock().unwrap().is_empty());
}

fn pack_body(id: &str, zip: &[u8], key_id: Option<&str>) -> Value {
    let mut body = json!({
        "id": id,
        "version": "1.0.0",
        "build": 1,
        "minShellBuild": 0,
        "url": format!("assets/{id}.zip"),
        "sha256": sha256_hex(zip),
        "size": zip.len(),
        "entry": "index.html",
        "permissions": ["storage.scoped"],
        "publishedAt": 1,
    });
    if let Some(key_id) = key_id {
        body["releaseKeyId"] = json!(key_id);
    }
    body
}

#[test]
fn pack_install_decides_only_from_signed_pack_json() {
    let dir = TempDir::new().unwrap();
    let kp = TestKeypair::generate();
    let mgr = open(dir.path(), &kp);
    let genuine_zip = make_zip(&[("index.html", b"<html>pack</html>")]);
    let evil_zip = make_zip(&[("index.html", b"<script>steal()</script>")]);
    let (pack_json, pack_sig) = kp.signed_json(&pack_body("mini-game", &genuine_zip, None));

    // 换掉清单里的摘要去配恶意包，原签名对不上。
    let swapped = serde_json::to_vec(&pack_body("mini-game", &evil_zip, None)).unwrap();
    assert!(matches!(
        mgr.install_pack_zip(&swapped, &pack_sig, &evil_zip, None, false),
        Err(OtaError::Crypto(_))
    ));
    // 攻击者自签的清单同样拒绝。
    let (forged_json, forged_sig) =
        TestKeypair::generate().signed_json(&pack_body("mini-game", &evil_zip, None));
    assert!(matches!(
        mgr.install_pack_zip(&forged_json, &forged_sig, &evil_zip, None, false),
        Err(OtaError::Crypto(_))
    ));
    // 签过名的清单配上被换掉的包体，摘要对不上。
    assert!(matches!(
        mgr.install_pack_zip(&pack_json, &pack_sig, &evil_zip, None, false),
        Err(OtaError::Crypto(_))
    ));
    assert!(mgr.state().packs.is_empty());

    mgr.install_pack_zip(&pack_json, &pack_sig, &genuine_zip, None, false)
        .unwrap();
    let state = mgr.state();
    let record = state.packs.get("mini-game").unwrap();
    assert_eq!(
        record.manifest.permissions,
        vec!["storage.scoped".to_owned()]
    );
    assert_eq!(record.manifest.size_bytes, genuine_zip.len() as u64);
}

#[test]
fn signed_revocations_revoke_packs_by_id_and_by_release_key() {
    let dir = TempDir::new().unwrap();
    let kp = TestKeypair::generate();
    let mgr = open(dir.path(), &kp);
    let zip = make_zip(&[("index.html", b"<html>pack</html>")]);

    let mut by_id = revocation_body(APP_ID, 1);
    by_id["revoked_packs"] = json!(["mini-game"]);
    let by_id = kp.signed_json(&by_id);
    let (pack_json, pack_sig) = kp.signed_json(&pack_body("mini-game", &zip, None));
    assert!(matches!(
        mgr.install_pack_zip(&pack_json, &pack_sig, &zip, signed(&by_id), false),
        Err(OtaError::Revoked(id)) if id == "mini-game"
    ));

    let mut by_key = revocation_body(APP_ID, 2);
    by_key["revoked_keys"] = json!(["K-2025"]);
    let by_key = kp.signed_json(&by_key);
    let (keyed_json, keyed_sig) = kp.signed_json(&pack_body("other-game", &zip, Some("k-2025")));
    assert!(matches!(
        mgr.install_pack_zip(&keyed_json, &keyed_sig, &zip, signed(&by_key), false),
        Err(OtaError::Revoked(id)) if id == "other-game"
    ));
    assert!(mgr.state().packs.is_empty());
}
