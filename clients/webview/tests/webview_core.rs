//! `kxed-webview` 核心集成测试：零中间层双向 IPC、256 帧背压/32 帧 ack、CAS 协议读取、多 WebView 子应用冻结注入、HostCapability SPI、Linux 探测与 C-ABI 边界。

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use http::StatusCode;
use kxed_client_core::ota::{
    BundleFetcher, BundleManifest, BundlePackage, OtaConfig, OtaError, OtaManager, PackManifest,
    SignedRevocations, sha256_hex,
};
use kxed_client_core::subapp::{
    HostConfirmation, PackAcl, SafeAreaInsets, SubAppHandler, SubAppRouter,
};
use kxed_client_core::{ClientHost, ClientOptions, Keychain};
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, AppErr};
use kxed_runtime::procedure::{ProcedurePlugin, Streamed, query, subscription};
use kxed_webview::capability::{HostCapabilityProvider, HostCapabilityRegistry};
use kxed_webview::ffi::{
    KxedMobileCore, kxed_webview_ota_create, kxed_webview_ota_free, kxed_webview_ota_free_asset,
    kxed_webview_ota_notify_ready, kxed_webview_ota_resolve_asset,
};
use kxed_webview::ipc::{IpcDispatcher, IpcInbound, IpcOutbound, bridge_init_script};
use kxed_webview::linux_probe::{LinuxEnvSnapshot, LinuxWebKitProbe};
use kxed_webview::protocol::{
    WebviewOriginCacheClearer, serve_subapp_request, serve_webview_request,
};
use kxed_webview::subapp::{SubAppBounds, WebviewSubAppManager};
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::ffi::CString;
use std::future::Future;
use std::io::Write;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use tempfile::TempDir;

#[derive(Debug, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
struct EchoInput {
    #[garde(length(min = 1))]
    msg: String,
}

#[query(name = "wv.echo", public)]
async fn wv_echo(_ctx: &AppCtx, input: EchoInput) -> Result<Value, AppErr> {
    Ok(json!({ "echo": input.msg }))
}

#[subscription(name = "wv.stream", public)]
async fn wv_stream(_ctx: &AppCtx) -> Result<Streamed<u64>, AppErr> {
    Ok(Streamed::new(futures_util::stream::iter((0..40).map(Ok))))
}

struct ClipboardCapability;
impl HostCapabilityProvider for ClipboardCapability {
    fn capability_name(&self) -> &str {
        "clipboard"
    }

    fn invoke<'a>(
        &'a self,
        action: &'a str,
        payload: Value,
    ) -> Pin<Box<dyn Future<Output = Result<Value, AppErr>> + Send + 'a>> {
        Box::pin(async move { Ok(json!({ "action": action, "text": payload["text"] })) })
    }
}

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
                .ok_or_else(|| OtaError::Fetch(url.to_owned()))
        })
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
async fn webview_bidirectional_ipc_stream_capability_and_origin_guard() {
    let mut near = PluginHarness::new()
        .plugin(ProcedurePlugin::new())
        .boot_http(kxed_core::http::Router::new(), None)
        .await
        .unwrap();
    let kc = Keychain::with_store(keyring_core::mock::Store::new().unwrap(), "dev.kxed.wv");
    let opts = ClientOptions::new().capabilities(kxed_client_core::host::WEBVIEW_CAPABILITIES);
    let host = ClientHost::new(near.app(), kc, opts).unwrap();

    let caps = HostCapabilityRegistry::new();
    caps.register(Arc::new(ClipboardCapability));
    let dispatcher = IpcDispatcher::new(host, None, caps);

    let init = bridge_init_script("function(s){window.ipc.postMessage(s);}");
    assert!(init.contains("__kxed_ipc__"));
    assert!(init.contains("subscribe"));
    assert!(init.contains("Object.freeze"));

    let out = Arc::new(Mutex::new(Vec::<IpcOutbound>::new()));
    let sink: Arc<dyn Fn(IpcOutbound) -> bool + Send + Sync> = {
        let out = out.clone();
        Arc::new(move |msg| {
            out.lock().unwrap().push(msg);
            true
        })
    };

    // 正常调用
    dispatcher
        .dispatch_raw(
            "main",
            "kxed-app://localhost",
            r#"{"type":"call","callId":"c1","name":"wv.echo","input":{"msg":"hello"}}"#,
            sink.clone(),
        )
        .await;
    assert!(matches!(
        &out.lock().unwrap()[0],
        IpcOutbound::Resolve { call_id, result } if call_id == "c1" && result["echo"] == "hello"
    ));

    // HostCapability SPI 调用
    out.lock().unwrap().clear();
    dispatcher
        .dispatch_raw(
            "main",
            "kxed-app://localhost",
            r#"{"type":"capability","callId":"cap1","capability":"clipboard","action":"write","payload":{"text":"ok"}}"#,
            sink.clone(),
        )
        .await;
    assert!(matches!(
        &out.lock().unwrap()[0],
        IpcOutbound::Resolve { call_id, result } if call_id == "cap1" && result["text"] == "ok"
    ));

    // 主壳禁止伪造 SubCall 与外域调用
    out.lock().unwrap().clear();
    dispatcher
        .dispatch_raw(
            "main",
            "kxed-app://localhost",
            r#"{"type":"sub_call","callId":"s1","appId":"game.x","name":"sub.profile.get"}"#,
            sink.clone(),
        )
        .await;
    assert!(matches!(
        &out.lock().unwrap()[0],
        IpcOutbound::Reject { call_id, .. } if call_id == "s1"
    ));

    // 流式 + ack
    out.lock().unwrap().clear();
    dispatcher
        .dispatch(
            "main",
            "kxed-app://localhost",
            IpcInbound::Call {
                call_id: "st1".to_owned(),
                name: "wv.stream".to_owned(),
                input: Value::Null,
                idempotency_key: None,
                confirmation: None,
                stream: true,
            },
            sink.clone(),
        )
        .await;
    dispatcher
        .dispatch(
            "main",
            "kxed-app://localhost",
            IpcInbound::Ack {
                call_id: "st1".to_owned(),
                n: 32,
            },
            sink,
        )
        .await;
    assert_eq!(out.lock().unwrap().len(), 41, "40 items + 1 done frame");
    near.shutdown().await.unwrap();
}

struct SubStub;
impl SubAppHandler for SubStub {
    fn handle<'a>(
        &'a self,
        _app_id: &'a str,
        procedure: &'a str,
        input: Value,
    ) -> Pin<Box<dyn Future<Output = Result<Value, AppErr>> + Send + 'a>> {
        Box::pin(async move { Ok(json!({ "ok": procedure, "input": input })) })
    }
}

struct RejectPayment;
impl HostConfirmation for RejectPayment {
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
async fn webview_cas_protocol_subapp_container_and_c_abi() {
    let dir = TempDir::new().unwrap();
    let rng = SystemRandom::new();
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
    let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
    let pub_b64 = BASE64.encode(kp.public_key().as_ref());

    let cfg = OtaConfig::new("dev.kxed.wv", "1.0.0", &pub_b64);
    let ota = OtaManager::open(dir.path(), cfg).unwrap();

    let z = make_zip(&[("index.html", b"<html>wv-main</html>")]);
    let manifest = BundleManifest {
        version: "1.0.0".to_owned(),
        build: 1,
        notes: None,
        package: Some(BundlePackage {
            url: "https://cdn/wv.zip".to_owned(),
            sha256: sha256_hex(&z),
            size: z.len() as u64,
            build: 1,
            min_runtime: "1.0.0".to_owned(),
            release_key_id: None,
        }),
        platforms: BTreeMap::new(),
        published_at: 1,
    };
    let m_bytes = serde_json::to_vec(&manifest).unwrap();
    let m_sig = BASE64.encode(kp.sign(&m_bytes).as_ref());
    // 与服务端 `revocations.json` 一致的 snake_case 响应体及其分离签名。
    let rev_bytes = serde_json::to_vec(&json!({
        "app_id": "dev.kxed.wv",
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
    let fetcher = StaticFetcher(HashMap::from([("https://cdn/wv.zip".to_owned(), z)]));
    ota.check_and_stage(&m_bytes, &m_sig, Some(rev), &fetcher)
        .await
        .unwrap();
    let clearer = WebviewOriginCacheClearer::new();
    ota.activate_staged(Some(&clearer)).unwrap();
    ota.notify_ready().unwrap();
    assert_eq!(clearer.cleared_origins(), vec!["kxed-app://localhost"]);

    let main_resp = serve_webview_request(&ota, "kxed-app://localhost/index.html");
    assert_eq!(main_resp.status(), StatusCode::OK);
    assert_eq!(main_resp.body(), b"<html>wv-main</html>");

    // 安装子应用分包并经 kxed-app://subapp-<id>/ 读取 CAS 池
    let pack_zip = make_zip(&[("index.html", b"<html>wingo-game</html>")]);
    let pack_manifest = PackManifest {
        id: "game.wingo".to_owned(),
        version: "1.0.0".to_owned(),
        min_shell_build: 1,
        sha256: sha256_hex(&pack_zip),
        size_bytes: pack_zip.len() as u64,
        release_key_id: None,
        entry: Some("index.html".to_owned()),
        permissions: vec!["auth.profile_readonly".to_owned()],
        connect_src: vec!["https://game.example.com".to_owned()],
        assets: Vec::new(),
    };
    let acl = PackAcl::from_manifest(&pack_manifest).unwrap();
    let pack_json = serde_json::to_vec(&pack_manifest).unwrap();
    let pack_sig = BASE64.encode(kp.sign(&pack_json).as_ref());
    ota.install_pack_zip(&pack_json, &pack_sig, &pack_zip, Some(rev), false)
        .unwrap();

    let sub_resp = serve_webview_request(&ota, "kxed-app://subapp-game.wingo/index.html");
    assert_eq!(sub_resp.status(), StatusCode::OK);
    assert_eq!(sub_resp.body(), b"<html>wingo-game</html>");

    let mut router =
        SubAppRouter::new(Arc::new(SubStub)).with_confirmation(Arc::new(RejectPayment));
    router.register_pack(acl);
    let mgr = WebviewSubAppManager::new(router);
    let spec = mgr
        .prepare_child(
            "game.wingo",
            SubAppBounds {
                x: 0.0,
                y: 60.0,
                width: 400.0,
                height: 600.0,
            },
            &SafeAreaInsets::default(),
            "function(m){}",
        )
        .await
        .unwrap();
    assert!(spec.init_script.contains("Object.freeze"));
    assert_eq!(mgr.active_count().await, 1);

    let ok_js = mgr
        .dispatch_subapp_ipc(
            "game.wingo",
            r#"{"type":"sub_call","callId":"1","appId":"game.wingo","name":"sub.profile.get","input":null}"#,
        )
        .await;
    assert!(ok_js.contains("\"type\":\"resolve\""));

    let denied_js = mgr
        .dispatch_subapp_ipc(
            "game.wingo",
            r#"{"type":"sub_call","callId":"2","appId":"game.wingo","name":"kxed_rpc","input":null}"#,
        )
        .await;
    assert!(denied_js.contains("subapp_host_rpc_forbidden"));
    assert!(mgr.close_child("game.wingo").await);

    // C-ABI 边界测试
    let c_dir = CString::new(dir.path().to_str().unwrap()).unwrap();
    let c_id = CString::new("dev.kxed.wv").unwrap();
    let c_ver = CString::new("1.0.0").unwrap();
    let c_pk = CString::new(pub_b64).unwrap();
    let c_uri = CString::new("kxed-app://localhost/index.html").unwrap();
    #[allow(unsafe_code)]
    unsafe {
        let ptr =
            kxed_webview_ota_create(c_dir.as_ptr(), c_id.as_ptr(), c_ver.as_ptr(), c_pk.as_ptr());
        assert!(!ptr.is_null());
        let resp = kxed_webview_ota_resolve_asset(ptr, c_uri.as_ptr());
        assert_eq!(resp.status, 200);
        let slice = std::slice::from_raw_parts(resp.data, resp.len);
        assert_eq!(slice, b"<html>wv-main</html>");
        kxed_webview_ota_free_asset(resp);
        assert!(kxed_webview_ota_notify_ready(ptr));
        kxed_webview_ota_free(ptr);
    }

    // 确认 KxedMobileCore 零端口构造可编译与运行
    let mut near = PluginHarness::new()
        .plugin(ProcedurePlugin::new())
        .boot_http(kxed_core::http::Router::new(), None)
        .await
        .unwrap();
    let kc = Keychain::with_store(keyring_core::mock::Store::new().unwrap(), "dev.kxed.wv");
    let app_ctx = near.app().clone();
    let mobile_dir = dir.path().join("mobile");
    let replies = tokio::task::spawn_blocking(move || {
        let mobile = KxedMobileCore::new(
            &app_ctx,
            kc,
            ClientOptions::new(),
            mobile_dir,
            OtaConfig::new(
                "dev.kxed.wv",
                "1.0.0",
                "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
            ),
        )
        .unwrap();
        mobile.handle_ipc_sync(
            "main",
            "kxed-app://localhost",
            r#"{"type":"call","callId":"m1","name":"wv.echo","input":{"msg":"ok"}}"#,
        )
    })
    .await
    .unwrap();
    assert!(
        matches!(&replies[0], IpcOutbound::Resolve { call_id, result } if call_id == "m1" && result["echo"] == "ok")
    );
    near.shutdown().await.unwrap();
}

#[test]
fn linux_webkitgtk_downgrade_probe_detects_wayland_and_nvidia() {
    let wayland_nvidia = LinuxWebKitProbe::evaluate(&LinuxEnvSnapshot {
        session_type: Some("wayland".to_owned()),
        wayland_display: Some("wayland-0".to_owned()),
        gpu_vendor: Some("NVIDIA Corporation".to_owned()),
        ..Default::default()
    });
    assert!(wayland_nvidia.disable_dmabuf);
    assert!(wayland_nvidia.disable_compositing);

    let x11 = LinuxWebKitProbe::evaluate(&LinuxEnvSnapshot {
        session_type: Some("x11".to_owned()),
        ..Default::default()
    });
    assert!(!x11.disable_dmabuf);
    assert!(!x11.software_raster);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn webview_subapp_protocol_isolation_and_ipc_throughput() {
    let dir = TempDir::new().unwrap();
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
    let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
    let pub_b64 = BASE64.encode(kp.public_key().as_ref());
    let cfg = OtaConfig::new("dev.kxed.wv", "1.0.0", &pub_b64);
    let ota = OtaManager::open(dir.path(), cfg).unwrap();
    let mut builtin = BTreeMap::new();
    builtin.insert("index.html".to_owned(), b"<html>host-shell</html>".to_vec());
    ota.set_builtin_fallback(builtin).unwrap();

    let zip = make_zip(&[("index.html", b"<html>sub-game</html>")]);
    let pack = PackManifest {
        id: "game.a".to_owned(),
        version: "1.0.0".to_owned(),
        min_shell_build: 0,
        sha256: sha256_hex(&zip),
        size_bytes: zip.len() as u64,
        release_key_id: None,
        entry: Some("index.html".to_owned()),
        permissions: vec![],
        connect_src: vec![],
        assets: vec![],
    };
    let pack_json = serde_json::to_vec(&pack).unwrap();
    let pack_sig = BASE64.encode(kp.sign(&pack_json).as_ref());
    // 服务端尚未发布吊销表（404）。
    ota.install_pack_zip(&pack_json, &pack_sig, &zip, None, false)
        .unwrap();

    assert_eq!(
        serve_subapp_request(&ota, "game.a", "kxed-app://subapp-game.a/index.html").body(),
        b"<html>sub-game</html>"
    );
    assert_eq!(
        serve_subapp_request(&ota, "game.a", "kxed-app://localhost/index.html").status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        serve_subapp_request(&ota, "game.a", "kxed-app://subapp-game.b/index.html").status(),
        StatusCode::FORBIDDEN
    );

    let mut near = PluginHarness::new()
        .plugin(ProcedurePlugin::new())
        .boot_http(kxed_core::http::Router::new(), None)
        .await
        .unwrap();
    let kc = Keychain::with_store(keyring_core::mock::Store::new().unwrap(), "dev.kxed.wv");
    let host = ClientHost::new(near.app(), kc, ClientOptions::new()).unwrap();
    let dispatcher = IpcDispatcher::new(host, None, HostCapabilityRegistry::new());
    let ok_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let ok_c = ok_count.clone();
    let sink: Arc<dyn Fn(IpcOutbound) -> bool + Send + Sync> = Arc::new(move |msg| {
        if matches!(msg, IpcOutbound::Resolve { .. }) {
            ok_c.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        true
    });
    let t = std::time::Instant::now();
    for i in 0..200 {
        let payload =
            format!(r#"{{"type":"call","callId":"b{i}","name":"wv.echo","input":{{"msg":"hi"}}}}"#);
        dispatcher
            .dispatch_raw("main", "kxed-app://localhost", &payload, sink.clone())
            .await;
    }
    let us_per_call = t.elapsed().as_micros() / 200;
    assert_eq!(ok_count.load(std::sync::atomic::Ordering::Relaxed), 200);
    println!("bench webview_ipc_roundtrip={us_per_call}us/op");
    near.shutdown().await.unwrap();
}
