use super::*;
use crate::web_ssr::{
    scan_ssr_bundle_blacklisted_imports, smoke_check_ssr_bundle, verify_ssr_bundle_file,
    SmokeOptions, WebSsrError, WebSsrPlugin,
};
use axum::body::Body;
use axum::http::StatusCode;

#[test]
fn static_scanner_blocks_blacklisted_node_and_llrt_imports() {
    for bad in [
        "import fs from 'node:fs';",
        "import { readFile } from 'fs/promises';",
        "import net from 'net';",
        "import http from 'node:http';",
        "import os from 'node:os';",
        "import dgram from 'dgram';",
        "import { exec } from 'node:child_process';",
        "import tls from 'node:tls';",
        "import dns from 'dns';",
        "import x from 'llrt:fs';",
        "const p = require('child_process');",
        "const proc = import('node:process');",
    ] {
        let err = scan_ssr_bundle_blacklisted_imports(bad).unwrap_err();
        assert!(
            matches!(err, WebSsrError::SandboxViolation(_)),
            "expected SandboxViolation for `{bad}`, got {err:?}"
        );
    }

    let ok_bundle = r#"
        import { URL } from 'url';
        import { Buffer } from 'node:buffer';
        import crypto from 'node:crypto';
        export async function render(req) {
            return { status: 200, html: new URL(req.url).pathname };
        }
    "#;
    scan_ssr_bundle_blacklisted_imports(ok_bundle).expect("whitelisted imports must pass");
}

#[tokio::test]
async fn whitelisted_web_apis_work_and_forbidden_modules_and_globals_fail() {
    let ssr_js = r#"
        import { URL, URLSearchParams } from 'url';
        import { Buffer } from 'buffer';
        import { randomUUID } from 'node:crypto';
        import { EventEmitter } from 'events';
        import { ReadableStream } from 'stream/web';
        import { TextEncoder, TextDecoder } from 'util';

        export async function render(req) {
            const u = new URL(req.url);
            const params = new URLSearchParams(u.search);
            const uuid = randomUUID();
            const enc = new TextEncoder();
            const dec = new TextDecoder();
            const bytes = enc.encode('hello-ssr');
            const b64 = Buffer.from(bytes).toString('base64');
            const emitter = new EventEmitter();
            let heard = '';
            emitter.on('ping', (v) => { heard = v; });
            emitter.emit('ping', 'ok');
            const rs = new ReadableStream({
                start(c) { c.enqueue('chunk'); c.close(); }
            });
            const reader = rs.getReader();
            const first = await reader.read();
            const ac = new AbortController();
            const dt = new Intl.DateTimeFormat('en-US', { timeZone: 'UTC' }).format(new Date(0));

            await new Promise((resolve) => setTimeout(resolve, 1));

            let fsBlocked = false;
            try { await import('node:fs'); } catch { fsBlocked = true; }
            let netBlocked = false;
            try { await import('net'); } catch { netBlocked = true; }
            let childBlocked = false;
            try { await import('child_process'); } catch { childBlocked = true; }
            let storageBlocked = false;
            try { localStorage.getItem('k'); } catch { storageBlocked = true; }
            let fetchBlocked = false;
            try { fetch('http://127.0.0.1'); } catch { fetchBlocked = true; }
            let reqBlocked = false;
            try { require('fs'); } catch { reqBlocked = true; }

            return {
                status: 200,
                html: JSON.stringify({
                    path: u.pathname,
                    q: params.get('q'),
                    uuidLen: uuid.length,
                    decoded: dec.decode(bytes),
                    b64,
                    heard,
                    streamChunk: first.value,
                    aborted: ac.signal.aborted,
                    dt,
                    typeofWindow: typeof window,
                    typeofDocument: typeof document,
                    typeofProcess: typeof process,
                    fsBlocked,
                    netBlocked,
                    childBlocked,
                    storageBlocked,
                    fetchBlocked,
                    reqBlocked,
                })
            };
        }
    "#;

    let dir = make_ssr_dir(ssr_js);
    let (mut running, router) = boot_web_ssr(
        WebSsrPlugin::new()
            .with_dir(dir.path())
            .with_origin("https://app.test")
            .with_pool_size(1),
    )
    .await;

    let resp = get_response(
        &router,
        Request::get("/demo?q=solid").body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::OK);
    let body = read_body_string(resp).await;
    assert!(body.contains(r#""path":"/demo""#), "{body}");
    assert!(body.contains(r#""q":"solid""#), "{body}");
    assert!(body.contains(r#""uuidLen":36"#), "{body}");
    assert!(body.contains(r#""decoded":"hello-ssr""#), "{body}");
    assert!(body.contains(r#""heard":"ok""#), "{body}");
    assert!(body.contains(r#""streamChunk":"chunk""#), "{body}");
    assert!(body.contains(r#""typeofWindow":"undefined""#), "{body}");
    assert!(body.contains(r#""typeofDocument":"undefined""#), "{body}");
    assert!(body.contains(r#""typeofProcess":"undefined""#), "{body}");
    assert!(body.contains(r#""fsBlocked":true"#), "{body}");
    assert!(body.contains(r#""netBlocked":true"#), "{body}");
    assert!(body.contains(r#""childBlocked":true"#), "{body}");
    assert!(body.contains(r#""storageBlocked":true"#), "{body}");
    assert!(body.contains(r#""fetchBlocked":true"#), "{body}");
    assert!(body.contains(r#""reqBlocked":true"#), "{body}");

    running.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn offline_smoke_check_helper_verifies_valid_and_rejects_blacklisted() {
    let valid = r#"
        export async function render(req) {
            return { status: 200, html: `<p>${req.url}</p>` };
        }
    "#;
    let report = smoke_check_ssr_bundle(valid, SmokeOptions::default())
        .await
        .expect("smoke check ok");
    assert!(report.html_bytes > 0);
    assert_eq!(report.ssr_sha256.len(), 64);

    let dir = make_ssr_dir(valid);
    let file_report =
        verify_ssr_bundle_file(dir.path().join("server/ssr.js"), SmokeOptions::default())
            .await
            .expect("verify file ok");
    assert_eq!(file_report.ssr_sha256, report.ssr_sha256);

    let bad = r#"
        import fs from 'node:fs';
        export async function render() { return { html: '' }; }
    "#;
    let err = smoke_check_ssr_bundle(bad, SmokeOptions::default())
        .await
        .unwrap_err();
    assert!(matches!(err, WebSsrError::SandboxViolation(_)));

    let solid_ssr = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../kxed/examples/web-ssr-solid/web/dist/server/ssr.js");
    if solid_ssr.exists() {
        let solid_report = verify_ssr_bundle_file(&solid_ssr, SmokeOptions::default())
            .await
            .expect("SolidJS dist/server/ssr.js must pass QuickJS smoke check");
        assert!(solid_report.html_bytes > 100);
    }
}
