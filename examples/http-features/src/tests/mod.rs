mod pages;

use super::uploads::MAX_PART_BYTES;
use kxed::app::Running;
use kxed::serde_json::{json, Value};
use kxed::testing::EVENT_LIMIT;

async fn start(overrides: &[(&str, Value)]) -> Running {
    let mut loader = kxed::testing::config();
    let public = concat!(env!("CARGO_MANIFEST_DIR"), "/public");
    let locales = concat!(env!("CARGO_MANIFEST_DIR"), "/locales");
    let templates = concat!(env!("CARGO_MANIFEST_DIR"), "/templates");
    for (path, value) in [
        ("i18n.dir", json!(locales)),
        ("i18n.supported", json!(["en", "zh-CN"])),
        ("templates.dir", json!(templates)),
        ("server.http.h2.enabled", json!(true)),
        ("server.http.h2.h2c", json!(true)),
        (
            "static_files.mounts",
            json!([{ "route": "/assets", "dir": public }]),
        ),
    ]
    .into_iter()
    .chain(overrides.iter().cloned())
    {
        loader = loader.with_override(path, value).expect("override");
    }
    super::app().config(loader).start().await.expect("start")
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client")
}

#[kxed::tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn static_files_are_served_over_h2c_prior_knowledge() {
    let running = start(&[]).await;
    let h2c = reqwest::Client::builder()
        .no_proxy()
        .http2_prior_knowledge()
        .build()
        .expect("h2c client");
    let response = h2c
        .get(format!("http://{}/assets/index.html", running.http_addr()))
        .send()
        .await
        .expect("static file");
    let (status, version) = (response.status(), response.version());
    let etag = response.headers().get("etag").cloned();
    let body = response.text().await.expect("body");
    let http1 = client()
        .get(format!("http://{}/", running.http_addr()))
        .send()
        .await
        .expect("HTTP/1 request");
    let http1_version = http1.version();
    running.shutdown().await.expect("shutdown");
    assert_eq!(status, 200);
    assert_eq!(version, reqwest::Version::HTTP_2);
    assert!(etag.is_some(), "static files carry a strong ETag");
    assert!(body.contains("kxed http-features"), "{body}");
    assert_eq!(http1_version, reqwest::Version::HTTP_11);
}

/// 读到 `needle` 出现为止，返回读到的全部文本。
async fn read_until(response: &mut reqwest::Response, needle: &str) -> String {
    let mut text = String::new();
    kxed::tokio::time::timeout(EVENT_LIMIT, async {
        while let Some(chunk) = response.chunk().await.expect("read chunk") {
            text.push_str(&String::from_utf8_lossy(&chunk));
            if text.contains(needle) {
                return;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("stream did not reach {needle:?}: {text}"));
    text
}

#[kxed::tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn announcements_reach_the_room_event_stream() {
    let running = start(&[]).await;
    let base = format!("http://{}", running.http_addr());
    let mut events = client()
        .post(format!("{base}/_rpc/rooms.watch"))
        .json(&json!({ "room": "lobby" }))
        .send()
        .await
        .expect("subscribe");
    assert_eq!(events.headers()["content-type"], "text/event-stream");
    let accepted = client()
        .post(format!("{base}/_rpc/rooms.announce"))
        .json(&json!({ "room": "lobby", "text": "maintenance at noon" }))
        .send()
        .await
        .expect("announce");
    assert_eq!(accepted.status(), 200);
    let text = read_until(&mut events, "maintenance at noon").await;
    drop(events);
    running.shutdown().await.expect("shutdown");
    assert!(
        text.contains(
            r#"data: {"kind":"item","payload":{"room":"lobby","text":"maintenance at noon"}}"#
        ),
        "{text}"
    );
}

#[kxed::tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn json_handlers_answer_in_the_language_the_client_accepts() {
    let running = start(&[]).await;
    let base = format!("http://{}", running.http_addr());
    let fetch = |path: &str, accept: &str, cookie: Option<&str>| {
        let mut request = client()
            .get(format!("{base}{path}"))
            .header("accept-language", accept);
        if let Some(cookie) = cookie {
            request = request.header("cookie", cookie);
        }
        async move {
            let response = request.send().await.expect("request");
            let status = response.status();
            (status, response.json::<Value>().await.expect("JSON body"))
        }
    };
    let fallback = fetch("/greeting", "fr-FR", None).await;
    let chinese = fetch("/greeting", "zh-CN,zh;q=0.9,en;q=0.5", None).await;
    let chosen = fetch("/greeting", "zh-CN", Some("kxed_locale=en")).await;
    let welcome = fetch("/rooms/lobby", "zh-CN", None).await;
    let missing = fetch("/rooms/attic", "zh-CN", None).await;
    let switch = |tag: &'static str| client().post(format!("{base}/locale")).body(tag).send();
    let switched = switch("zh-CN").await.expect("switch");
    let switched_status = switched.status();
    let set_cookie = switched.headers()["set-cookie"]
        .to_str()
        .expect("ASCII cookie")
        .to_owned();
    let pair = set_cookie.split(';').next().expect("name=value").to_owned();
    let remembered = fetch("/greeting", "en", Some(pair.as_str())).await;
    let refused = switch("fr").await.expect("switch to fr").status();
    running.shutdown().await.expect("shutdown");
    assert_eq!(switched_status, 204);
    assert!(
        set_cookie.contains("HttpOnly; SameSite=Lax"),
        "{set_cookie}"
    );
    assert_eq!(pair, "kxed_locale=zh-CN");
    assert_eq!(remembered.1["locale"], "zh-CN", "the written cookie wins");
    assert_eq!(refused, 422, "only supported locales are written");
    assert_eq!(fallback.1, json!({ "locale": "en", "text": "Hello" }));
    assert_eq!(chinese.1, json!({ "locale": "zh-CN", "text": "你好" }));
    assert_eq!(chosen.1["locale"], "en", "the cookie beats Accept-Language");
    assert_eq!(welcome.1["text"], "欢迎来到 lobby");
    assert_eq!(missing.0, 404);
    assert_eq!(missing.1["error"], "room_not_found");
    assert_eq!(missing.1["message"], "房间 attic 不存在");
    assert_eq!(missing.1["status"], 404);
    assert!(missing.1["request_id"].is_string());
}

#[kxed::tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn validation_errors_carry_rule_codes_and_messages_in_the_accepted_language() {
    let running = start(&[]).await;
    let url = format!("http://{}/signup", running.http_addr());
    let submit = |accept: &str, body: Value| {
        client()
            .post(&url)
            .header("accept-language", accept)
            .json(&body)
            .send()
    };
    let valid = json!({ "username": "alice", "age": 30 });
    let accepted = submit("en", valid).await.expect("signup");
    let accepted = (accepted.status(), accepted.text().await.expect("body"));
    let invalid = json!({ "username": "al", "age": 9 });
    let chinese = submit("zh-CN", invalid.clone())
        .await
        .expect("zh-CN signup");
    let chinese_status = chinese.status();
    let chinese: Value = chinese.json().await.expect("JSON body");
    let english = submit("fr-FR", invalid).await.expect("fr-FR signup");
    let english: Value = english.json().await.expect("JSON body");
    running.shutdown().await.expect("shutdown");
    assert_eq!(accepted, (reqwest::StatusCode::OK, "alice (30)".to_owned()));
    assert_eq!(chinese_status, 422);
    assert_eq!(chinese["error"], "validation_failed");
    assert_eq!(
        chinese["fields"],
        json!({ "username": ["至少 3 个字符"], "age": ["不能小于 13"] })
    );
    let violations = chinese["violations"].as_array().expect("violations array");
    let of = |field: &str| {
        violations
            .iter()
            .find(|violation| violation["field"] == field)
            .unwrap_or_else(|| panic!("no violation for {field}: {violations:?}"))
    };
    assert_eq!(violations.len(), 2);
    assert_eq!(
        of("username"),
        &json!({
            "field": "username",
            "rule": "length_min",
            "params": { "min": "3" },
            "message": "至少 3 个字符"
        })
    );
    assert_eq!(of("age")["rule"], "range_min");
    assert_eq!(
        english["fields"]["username"],
        json!(["must be at least 3 characters"])
    );
}

fn png(len: usize) -> Vec<u8> {
    let mut content = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    content.resize(len, 0);
    content
}

async fn upload(url: &str, form: reqwest::multipart::Form) -> (u16, Value) {
    let response = client()
        .post(url)
        .multipart(form)
        .send()
        .await
        .expect("upload");
    let status = response.status().as_u16();
    (status, response.json().await.expect("upload reply"))
}

#[kxed::tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn uploads_report_each_part_and_reject_oversized_or_forged_files() {
    let running = start(&[]).await;
    let url = format!("http://{}/uploads", running.http_addr());
    let file = |content: Vec<u8>, name: &str| {
        reqwest::multipart::Part::bytes(content)
            .file_name(name.to_owned())
            .mime_str("image/png")
            .expect("mime")
    };
    let accepted = upload(
        &url,
        reqwest::multipart::Form::new()
            .text("title", "report")
            .part("file", file(png(2048), "a.png")),
    )
    .await;
    let oversized_len = usize::try_from(MAX_PART_BYTES).expect("fits") + 1;
    let oversized = upload(
        &url,
        reqwest::multipart::Form::new().part("file", file(png(oversized_len), "big.png")),
    )
    .await;
    let html = b"<!DOCTYPE html><script>alert(1)</script>".to_vec();
    let forged = upload(
        &url,
        reqwest::multipart::Form::new().part("file", file(html, "a.png")),
    )
    .await;
    running.shutdown().await.expect("shutdown");
    assert_eq!(accepted.0, 200, "{}", accepted.1);
    assert_eq!(
        accepted.1,
        json!({ "fields": [
            { "name": "title", "file_name": null, "mime": null, "bytes": 6 },
            { "name": "file", "file_name": "a.png", "mime": "image/png", "bytes": 2048 }
        ] })
    );
    assert_eq!(oversized.0, 413);
    assert_eq!(oversized.1["error"], "file_too_large");
    assert_eq!(forged.0, 422);
    assert_eq!(forged.1["error"], "validation_failed");
    assert_eq!(forged.1["violations"][0]["rule"], "file_type");
}

#[kxed::tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_clients_negotiate_http2_through_alpn() {
    let generated =
        rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).expect("certificate");
    let dir = tempfile::tempdir().expect("tempdir");
    let cert = dir.path().join("tls.crt");
    let key = dir.path().join("tls.key");
    std::fs::write(&cert, generated.cert.pem()).expect("write certificate");
    std::fs::write(&key, generated.signing_key.serialize_pem()).expect("write key");
    let running = start(&[
        ("server.http.h2.h2c", json!(false)),
        ("server.tls.enabled", json!(true)),
        ("server.tls.cert_path", json!(cert.display().to_string())),
        ("server.tls.key_path", json!(key.display().to_string())),
    ])
    .await;
    let addr = running.http_addr();
    let trusted =
        reqwest::Certificate::from_pem(generated.cert.pem().as_bytes()).expect("trust anchor");
    let https = reqwest::Client::builder()
        .no_proxy()
        .tls_certs_only([trusted])
        .resolve("localhost", addr)
        .build()
        .expect("HTTPS client");
    let response = https
        .get(format!("https://localhost:{}/", addr.port()))
        .send()
        .await
        .expect("HTTPS request");
    let version = response.version();
    let body = response.text().await.expect("body");
    let plaintext = client().get(format!("http://{addr}/")).send().await;
    running.shutdown().await.expect("shutdown");
    assert_eq!(version, reqwest::Version::HTTP_2);
    assert_eq!(body, "http-features\n");
    assert!(
        plaintext.is_err(),
        "the HTTP listener only speaks TLS once server.tls is enabled"
    );
}
