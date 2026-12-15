use crate::web_ssr::{smoke_check_ssr_bundle, SmokeOptions, WebSsrError};
use std::path::Path;

const ECHO_BUNDLE: &str = r#"
    export async function render(req) {
        const p = req.context.plugins;
        return { status: 200, html: `<p>${req.url}|${p.demo ? p.demo.greeting : 'none'}</p>` };
    }
"#;

fn write_request(dir: &Path, body: &str) -> std::path::PathBuf {
    let path = dir.join("request.json");
    std::fs::write(&path, body).expect("write request");
    path
}

#[tokio::test]
async fn request_file_plugins_and_url_reach_render() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = write_request(
        dir.path(),
        r#"{"url":"http://example.test/home","context":{"plugins":{"demo":{"greeting":"hi"}}}}"#,
    );
    let options = SmokeOptions::from_cli(Some(&path), None)
        .await
        .expect("options");
    let with_data = smoke_check_ssr_bundle(ECHO_BUNDLE, options)
        .await
        .expect("smoke ok");
    let default = smoke_check_ssr_bundle(ECHO_BUNDLE, SmokeOptions::default())
        .await
        .expect("smoke ok");
    // html 长度可区分：默认 `http://127.0.0.1/|none` 与覆盖后 `http://example.test/home|hi`。
    let expected = "<p>http://example.test/home|hi</p>".len();
    assert_eq!(with_data.html_bytes, expected);
    assert_eq!(default.html_bytes, "<p>http://127.0.0.1/|none</p>".len());
}

#[tokio::test]
async fn invalid_request_file_is_rejected() {
    let dir = tempfile::tempdir().expect("tempdir");
    let missing = dir.path().join("missing.json");
    assert!(SmokeOptions::from_cli(Some(&missing), None).await.is_err());
    for body in [
        "not json",
        r#"{"url":1}"#,
        r#"{"context":{"plugins":[]}}"#,
        r#"{"url":"not a url"}"#,
    ] {
        let path = write_request(dir.path(), body);
        let err = SmokeOptions::from_cli(Some(&path), None)
            .await
            .expect_err(body);
        assert!(
            matches!(err, WebSsrError::Runtime(_) | WebSsrError::InvalidOrigin(_)),
            "{body}: {err}"
        );
    }
}

#[tokio::test]
async fn zero_stack_limit_is_rejected_and_positive_applies() {
    assert!(SmokeOptions::from_cli(None, Some(0)).await.is_err());
    let options = SmokeOptions::from_cli(None, Some(2 * 1024 * 1024))
        .await
        .expect("options");
    assert_eq!(options.stack_limit_bytes, Some(2 * 1024 * 1024));
    smoke_check_ssr_bundle(ECHO_BUNDLE, options)
        .await
        .expect("smoke with stack limit");
}
