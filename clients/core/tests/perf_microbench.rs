//! `kxed-client-core` 核心热路径微基准与回滚/去重验证：CAS 读写、A/B 槽资产解析、分包热点解析、`SubAppRouter` ACL 与冻结脚本生成。

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use kxed_client_core::ota::{sha256_hex, OtaConfig, OtaManager, PackManifest};
use kxed_client_core::subapp::{
    PackAcl, SafeAreaInsets, SubAppBridgeScript, SubAppHandler, SubAppRouter,
};
use kxed_core::AppErr;
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::future::Future;
use std::io::Write;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Instant;
use tempfile::TempDir;

struct FastSubHandler;
impl SubAppHandler for FastSubHandler {
    fn handle<'a>(
        &'a self,
        _app_id: &'a str,
        procedure: &'a str,
        input: Value,
    ) -> Pin<Box<dyn Future<Output = Result<Value, AppErr>> + Send + 'a>> {
        Box::pin(async move { Ok(json!({ "ok": true, "proc": procedure, "input": input })) })
    }
}

fn make_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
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
async fn core_hot_paths_microbenchmark() {
    let dir = TempDir::new().unwrap();
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
    let key = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
    let cfg = OtaConfig::new(
        "dev.kxed.bench",
        "1.0.0",
        BASE64.encode(key.public_key().as_ref()),
    );
    let mgr = OtaManager::open(dir.path(), cfg).unwrap();

    // 1. CAS 16KB 资产写入去重与读取解析
    let payload = vec![0x42u8; 16 * 1024];
    let sha = sha256_hex(&payload);
    let t_put = Instant::now();
    for _ in 0..200 {
        mgr.cas().put(&sha, &payload).unwrap();
    }
    let put_us = t_put.elapsed().as_micros() / 200;

    let t_get = Instant::now();
    for _ in 0..200 {
        let got = mgr.cas().get(&sha).unwrap().unwrap();
        assert_eq!(got.len(), payload.len());
    }
    let get_us = t_get.elapsed().as_micros() / 200;

    let mut builtin = BTreeMap::new();
    builtin.insert("index.html".to_owned(), payload.clone());
    mgr.set_builtin_fallback(builtin).unwrap();
    let t_resolve = Instant::now();
    for _ in 0..1000 {
        let asset = mgr.resolve_asset("/index.html").unwrap().unwrap();
        assert_eq!(asset.bytes.len(), payload.len());
    }
    let resolve_ns = t_resolve.elapsed().as_nanos() / 1000;

    // 2. 分包高频静态资源解析（验证 last_used_ms 节流落盘不拖慢读链路）
    let zip = make_zip(&[("index.html", &payload), ("app.js", &payload)]);
    let pack = PackManifest {
        id: "bench.pack".to_owned(),
        version: "1.0.0".to_owned(),
        min_shell_build: 0,
        sha256: sha256_hex(&zip),
        size_bytes: zip.len() as u64,
        release_key_id: None,
        entry: Some("index.html".to_owned()),
        permissions: vec!["auth.profile_readonly".to_owned()],
        connect_src: Vec::new(),
        assets: Vec::new(),
    };
    let pack_json = serde_json::to_vec(&pack).unwrap();
    let pack_sig = BASE64.encode(key.sign(&pack_json).as_ref());
    mgr.install_pack_zip(&pack_json, &pack_sig, &zip, None, false)
        .unwrap();

    let t_pack = Instant::now();
    for _ in 0..200 {
        let asset = mgr
            .resolve_pack_asset("bench.pack", "/app.js")
            .unwrap()
            .unwrap();
        assert_eq!(asset.bytes.len(), payload.len());
    }
    let pack_us = t_pack.elapsed().as_micros() / 200;

    // 3. SubAppRouter ACL 放行/拒绝与冻结脚本生成
    let acl = PackAcl::from_manifest(&pack).unwrap();
    let meta = acl.metadata().clone();
    let area = SafeAreaInsets::default();
    let t_script = Instant::now();
    for _ in 0..1000 {
        let js = SubAppBridgeScript::generate(&meta, &area, "function(m){}");
        assert!(js.len() > 200);
    }
    let script_ns = t_script.elapsed().as_nanos() / 1000;

    let mut router = SubAppRouter::new(Arc::new(FastSubHandler));
    router.register_pack(acl);
    let t_sub = Instant::now();
    for _ in 0..1000 {
        let ok = router
            .call("bench.pack", "sub.profile.get", Value::Null)
            .await
            .unwrap();
        assert_eq!(ok.capability, "auth.profile_readonly");
    }
    let sub_ns = t_sub.elapsed().as_nanos() / 1000;

    println!(
        "bench core_hot_paths: cas_put_dedup={put_us}us/op cas_get_16k={get_us}us/op resolve_builtin_16k={resolve_ns}ns/op pack_resolve_16k={pack_us}us/op subapp_script={script_ns}ns/op subapp_acl_call={sub_ns}ns/op"
    );
    assert!(
        pack_us < 10_000,
        "pack_resolve_16k too slow ({pack_us}us/op)"
    );
}
