use super::super::mount;
use super::send;
use kxed_core::http::{Body, Request, Router, StatusCode};

#[tokio::test]
async fn serve_dir_conditional_requests_follow_rfc9110_with_strong_etag() {
    use kxed_core::http::header::{
        ETAG, IF_MATCH, IF_MODIFIED_SINCE, IF_NONE_MATCH, IF_UNMODIFIED_SINCE,
    };

    let dir = tempfile::tempdir().expect("static dir");
    std::fs::write(dir.path().join("app.js"), "console.log(1);").unwrap();
    let static_mount = crate::server::StaticMount {
        route: "/static".to_owned(),
        dir: dir.path().to_path_buf(),
        cache_control: None,
        index_html: true,
        precompressed_gzip: false,
        precompressed_br: false,
        precompressed_zstd: false,
    };
    let (router, _) = mount(Router::new(), &[static_mount], &[]).expect("mount");

    let first = router
        .call_oneshot(
            Request::builder()
                .uri("/static/app.js")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(first.status(), StatusCode::OK);
    let etag = first.headers()[ETAG].to_str().unwrap().to_owned();
    assert!(!etag.starts_with("W/"), "ETag must be strong: {etag}");
    assert_eq!(
        etag.trim_matches('"').split('-').count(),
        3,
        "ETag must include len-secs-nanos: {etag}"
    );

    // If-None-Match 不匹配时，即便 If-Modified-Since 在未来也不能退回判 304。
    let res = router
        .call_oneshot(
            Request::builder()
                .uri("/static/app.js")
                .header(IF_NONE_MATCH, "\"stale-tag\"")
                .header(IF_MODIFIED_SINCE, "Wed, 21 Oct 2099 07:28:00 GMT")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(res.status(), StatusCode::OK);

    // If-Match 不匹配（或弱 ETag 强比较失败）返回 412。
    let weak_etag = format!("W/{etag}");
    for bad in ["\"other\"", weak_etag.as_str()] {
        let res = router
            .call_oneshot(
                Request::builder()
                    .uri("/static/app.js")
                    .header(IF_MATCH, bad)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(res.status(), StatusCode::PRECONDITION_FAILED, "{bad}");
    }

    // If-Match 匹配强 ETag 返回 200（即使带过期的 If-Unmodified-Since 也应忽略后者）。
    let res = router
        .call_oneshot(
            Request::builder()
                .uri("/static/app.js")
                .header(IF_MATCH, etag.as_str())
                .header(IF_UNMODIFIED_SINCE, "Fri, 09 Aug 1996 14:21:40 GMT")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(res.status(), StatusCode::OK);

    // 无 If-Match 时，过期的 If-Unmodified-Since 返回 412。
    let res = router
        .call_oneshot(
            Request::builder()
                .uri("/static/app.js")
                .header(IF_UNMODIFIED_SINCE, "Fri, 09 Aug 1996 14:21:40 GMT")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(res.status(), StatusCode::PRECONDITION_FAILED);
}

#[tokio::test]
async fn serve_dir_precompressed_negotiation_parses_numeric_q_and_sorts() {
    use kxed_core::http::header::{ACCEPT_ENCODING, CONTENT_ENCODING};

    let dir = tempfile::tempdir().expect("static dir");
    std::fs::write(dir.path().join("app.js"), "plain").unwrap();
    std::fs::write(dir.path().join("app.js.br"), "br-bytes").unwrap();
    std::fs::write(dir.path().join("app.js.gz"), "gz-bytes").unwrap();
    let static_mount = crate::server::StaticMount {
        route: "/static".to_owned(),
        dir: dir.path().to_path_buf(),
        cache_control: None,
        index_html: false,
        precompressed_gzip: true,
        precompressed_br: true,
        precompressed_zstd: false,
    };
    let (router, _) = mount(Router::new(), &[static_mount], &[]).expect("mount");

    // br;q=0.0 视为拒绝，选 gzip。
    let res = router
        .call_oneshot(
            Request::builder()
                .uri("/static/app.js")
                .header(ACCEPT_ENCODING, "br;q=0.0, gzip;q=0.5")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers()[CONTENT_ENCODING], "gzip");

    // 按数值 q 降序：gzip (0.9) 优先于 br (0.2)。
    let res = router
        .call_oneshot(
            Request::builder()
                .uri("/static/app.js")
                .header(ACCEPT_ENCODING, "br;q=0.2, gzip;q=0.9")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers()[CONTENT_ENCODING], "gzip");

    // br;q=0.0, * 排除 br，通配选中 gzip。
    let res = router
        .call_oneshot(
            Request::builder()
                .uri("/static/app.js")
                .header(ACCEPT_ENCODING, "br;q=0.0, *")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers()[CONTENT_ENCODING], "gzip");
}

#[tokio::test]
async fn serve_dir_trailing_slash_on_mount_root_and_regular_file() {
    let dir = tempfile::tempdir().expect("static dir");
    std::fs::write(dir.path().join("index.html"), "<h1>root</h1>").unwrap();
    std::fs::write(dir.path().join("app.js"), "console.log(1);").unwrap();
    let static_mount = crate::server::StaticMount {
        route: "/static".to_owned(),
        dir: dir.path().to_path_buf(),
        cache_control: None,
        index_html: true,
        precompressed_gzip: false,
        precompressed_br: false,
        precompressed_zstd: false,
    };
    let (mut router, _) = mount(Router::new(), &[static_mount], &[]).expect("mount");

    let (status_root_slash, body_root_slash, _) = send(
        &mut router,
        Request::builder()
            .uri("/static/")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status_root_slash, StatusCode::OK);
    assert_eq!(body_root_slash, "<h1>root</h1>");

    let (status_file_slash, _, _) = send(
        &mut router,
        Request::builder()
            .uri("/static/app.js/")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status_file_slash, StatusCode::NOT_FOUND);

    let (status_file, body_file, _) = send(
        &mut router,
        Request::builder()
            .uri("/static/app.js")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status_file, StatusCode::OK);
    assert_eq!(body_file, "console.log(1);");
}

#[tokio::test]
async fn serve_dir_guesses_mime_from_request_path_and_serves_precompressed_only_files() {
    use kxed_core::http::header::{ACCEPT_ENCODING, CONTENT_ENCODING, CONTENT_TYPE};

    let dir = tempfile::tempdir().expect("static dir");
    std::fs::write(dir.path().join("blob_no_ext"), "body{color:red}").unwrap();
    std::fs::write(dir.path().join("only.css.br"), "br-css").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(dir.path().join("blob_no_ext"), dir.path().join("alias.css"))
        .unwrap();

    let static_mount = crate::server::StaticMount {
        route: "/static".to_owned(),
        dir: dir.path().to_path_buf(),
        cache_control: None,
        index_html: false,
        precompressed_gzip: false,
        precompressed_br: true,
        precompressed_zstd: false,
    };
    let (router, _) = mount(Router::new(), &[static_mount], &[]).expect("mount");

    #[cfg(unix)]
    {
        let res = router
            .call_oneshot(
                Request::builder()
                    .uri("/static/alias.css")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()[CONTENT_TYPE], "text/css");
    }

    // 仅存在 .br 无原文件时，客户端接受 br 返回 200，不接受则返回 404。
    let res_br = router
        .call_oneshot(
            Request::builder()
                .uri("/static/only.css")
                .header(ACCEPT_ENCODING, "br")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(res_br.status(), StatusCode::OK);
    assert_eq!(res_br.headers()[CONTENT_ENCODING], "br");
    assert_eq!(res_br.headers()[CONTENT_TYPE], "text/css");

    let res_plain = router
        .call_oneshot(
            Request::builder()
                .uri("/static/only.css")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(res_plain.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn serve_dir_if_range_matches_strong_etag_and_http_date_or_falls_back_to_200() {
    use kxed_core::http::header::{CONTENT_RANGE, ETAG, IF_RANGE, LAST_MODIFIED, RANGE};

    let dir = tempfile::tempdir().expect("static dir");
    std::fs::write(dir.path().join("app.js"), "console.log(1);").unwrap();
    let static_mount = crate::server::StaticMount {
        route: "/static".to_owned(),
        dir: dir.path().to_path_buf(),
        cache_control: None,
        index_html: false,
        precompressed_gzip: false,
        precompressed_br: false,
        precompressed_zstd: false,
    };
    let (router, _) = mount(Router::new(), &[static_mount], &[]).expect("mount");

    let first = router
        .call_oneshot(
            Request::builder()
                .uri("/static/app.js")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(first.status(), StatusCode::OK);
    let etag = first.headers()[ETAG].to_str().unwrap().to_owned();
    let last_modified = first.headers()[LAST_MODIFIED].to_str().unwrap().to_owned();

    let call = |router: &Router, if_range: &str| {
        let req = Request::builder()
            .uri("/static/app.js")
            .header(RANGE, "bytes=0-6")
            .header(IF_RANGE, if_range)
            .body(Body::empty())
            .unwrap();
        let router = router.clone();
        async move {
            let res = router.call_oneshot(req).await;
            let status = res.status();
            let content_range = res
                .headers()
                .get(CONTENT_RANGE)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            let bytes = kxed_core::http::to_bytes(res.into_body(), 4096)
                .await
                .unwrap();
            (
                status,
                String::from_utf8(bytes.to_vec()).unwrap(),
                content_range,
            )
        }
    };

    // 强 ETag 命中 -> 206 Partial Content。
    let (status, body, content_range) = call(&router, etag.as_str()).await;
    assert_eq!(status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(body, "console");
    assert_eq!(content_range.as_deref(), Some("bytes 0-6/15"));

    // 强 ETag 不匹配 -> 忽略 Range 返回 200 全量。
    let (status, body, content_range) = call(&router, "\"stale-etag\"").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "console.log(1);");
    assert!(content_range.is_none());

    // 弱 ETag 按 RFC 9110 §13.1.5 强比较失败 -> 返回 200 全量。
    let weak_etag = format!("W/{etag}");
    let (status, body, content_range) = call(&router, weak_etag.as_str()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "console.log(1);");
    assert!(content_range.is_none());

    // HTTP-date 精确匹配 -> 206 Partial Content。
    let (status, body, content_range) = call(&router, last_modified.as_str()).await;
    assert_eq!(status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(body, "console");
    assert_eq!(content_range.as_deref(), Some("bytes 0-6/15"));

    // HTTP-date 不一致 -> 忽略 Range 返回 200 全量。
    let (status, body, content_range) = call(&router, "Fri, 09 Aug 1996 14:21:40 GMT").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "console.log(1);");
    assert!(content_range.is_none());
}

#[test]
fn decode_path_segment_strictly_decodes_and_rejects_traversal_or_malformed_escapes() {
    use super::super::decode_path_segment;
    use super::super::serve_dir_io::decode_path;
    use std::path::PathBuf;

    assert_eq!(decode_path_segment("a%20b+c").as_deref(), Some("a b+c"));
    assert_eq!(decode_path_segment("%E4%B8%ad").as_deref(), Some("中"));
    assert_eq!(
        decode_path("/docs/a%20b/%E4%B8%ad.txt"),
        Some(PathBuf::from("docs/a b/中.txt"))
    );
    assert_eq!(decode_path("/"), Some(PathBuf::new()));

    for bad in [
        "", ".", "..", "%2e", "%2e%2e", "a%2fb", "a%5cb", "a%00b", "%", "%2", "%zz", "%ff",
    ] {
        assert_eq!(decode_path_segment(bad), None, "{bad}");
    }
}
