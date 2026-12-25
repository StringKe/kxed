use super::support::*;
use kxed_core::http::{Method, Router, StatusCode};
use kxed_plugins::site_mount::{SiteMountArtifact, SiteMountRegistry};

const DATA: &[u8] = b"0123456789abcdef";
const INDEX: &[u8] = b"<html>home</html>";
const NOT_FOUND: &[u8] = b"<html>not found</html>";

#[tokio::test]
async fn ranges_conditional_requests_and_method_rejection() {
    let (stores, _store_dir) = local_stores();
    put_site(
        &stores,
        "sites/range",
        "v1",
        &[
            ("index.html", INDEX),
            ("404.html", NOT_FOUND),
            ("assets/data-abcdef.txt", DATA),
        ],
    )
    .await;
    let registry = SiteMountRegistry::new();
    registry
        .set(
            "range.test",
            SiteMountArtifact::new("sites/range", "v1").unwrap(),
        )
        .unwrap();
    let cache = tempfile::tempdir().unwrap();
    let mut running = boot(stores, site_plugin(&registry, &cache), Router::new()).await;
    let http = running.http().unwrap();
    let etag = format!("\"{}\"", sha256_hex(DATA));

    let (status, headers, body) = send(
        &http,
        Method::GET,
        "/assets/data-abcdef.txt",
        Some("range.test"),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(header(&headers, "content-length"), "16");
    assert_eq!(header(&headers, "accept-ranges"), "bytes");
    assert_eq!(header(&headers, "etag"), etag);
    assert_eq!(
        header(&headers, "content-type"),
        "text/plain; charset=utf-8"
    );
    assert_eq!(body, DATA);

    let (status, headers, body) = send(
        &http,
        Method::GET,
        "/assets/data-abcdef.txt",
        Some("range.test"),
        &[("range", "bytes=0-3")],
    )
    .await;
    assert_eq!(status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(header(&headers, "content-range"), "bytes 0-3/16");
    assert_eq!(header(&headers, "content-length"), "4");
    assert_eq!(header(&headers, "etag"), etag);
    assert_eq!(
        header(&headers, "cache-control"),
        "public, max-age=31536000, immutable"
    );
    assert_eq!(body, b"0123");

    let (status, headers, body) = send(
        &http,
        Method::GET,
        "/assets/data-abcdef.txt",
        Some("range.test"),
        &[("range", "bytes=10-")],
    )
    .await;
    assert_eq!(status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(header(&headers, "content-range"), "bytes 10-15/16");
    assert_eq!(body, b"abcdef");

    let (status, headers, body) = send(
        &http,
        Method::GET,
        "/assets/data-abcdef.txt",
        Some("range.test"),
        &[("range", "bytes=-4")],
    )
    .await;
    assert_eq!(status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(header(&headers, "content-range"), "bytes 12-15/16");
    assert_eq!(body, b"cdef");

    let (status, headers, body) = send(
        &http,
        Method::GET,
        "/assets/data-abcdef.txt",
        Some("range.test"),
        &[("range", "bytes=16-")],
    )
    .await;
    assert_eq!(status, StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(header(&headers, "content-range"), "bytes */16");
    assert_eq!(header(&headers, "content-length"), "0");
    assert!(body.is_empty());

    for ignored in ["bytes=5-2", "bytes=0-1,4-5", "items=0-1"] {
        let (status, _, body) = send(
            &http,
            Method::GET,
            "/assets/data-abcdef.txt",
            Some("range.test"),
            &[("range", ignored)],
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{ignored}");
        assert_eq!(body, DATA, "{ignored}");
    }

    let (status, headers, body) = send(
        &http,
        Method::GET,
        "/assets/data-abcdef.txt",
        Some("range.test"),
        &[("range", "bytes=0-3"), ("if-range", etag.as_str())],
    )
    .await;
    assert_eq!(status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(header(&headers, "content-range"), "bytes 0-3/16");
    assert_eq!(body, b"0123");

    let (status, _, body) = send(
        &http,
        Method::GET,
        "/assets/data-abcdef.txt",
        Some("range.test"),
        &[("range", "bytes=0-3"), ("if-range", "\"other\"")],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, DATA);

    let (status, headers, body) = send(
        &http,
        Method::GET,
        "/assets/data-abcdef.txt",
        Some("range.test"),
        &[("if-none-match", etag.as_str())],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_MODIFIED);
    assert_eq!(header(&headers, "etag"), etag);
    assert_eq!(
        header(&headers, "cache-control"),
        "public, max-age=31536000, immutable"
    );
    assert!(body.is_empty());

    let weak = format!("W/{etag}");
    let (status, _, _) = send(
        &http,
        Method::GET,
        "/assets/data-abcdef.txt",
        Some("range.test"),
        &[("if-none-match", weak.as_str())],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_MODIFIED);
    let (status, _, _) = send(
        &http,
        Method::GET,
        "/assets/data-abcdef.txt",
        Some("range.test"),
        &[("if-none-match", "*")],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_MODIFIED);
    let (status, _, body) = send(
        &http,
        Method::GET,
        "/assets/data-abcdef.txt",
        Some("range.test"),
        &[("if-none-match", "\"other\"")],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, DATA);

    let (status, headers, body) = send(
        &http,
        Method::HEAD,
        "/assets/data-abcdef.txt",
        Some("range.test"),
        &[("range", "bytes=0-3")],
    )
    .await;
    assert_eq!(status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(header(&headers, "content-range"), "bytes 0-3/16");
    assert_eq!(header(&headers, "content-length"), "4");
    assert!(body.is_empty());

    let (status, _, body) = send(
        &http,
        Method::HEAD,
        "/assets/data-abcdef.txt",
        Some("range.test"),
        &[("if-none-match", etag.as_str())],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_MODIFIED);
    assert!(body.is_empty());

    let (status, headers, body) = send(&http, Method::POST, "/", Some("range.test"), &[]).await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(header(&headers, "allow"), "GET, HEAD");
    assert!(!body.is_empty());

    let (status, _, body) = send(
        &http,
        Method::GET,
        "/missing",
        Some("range.test"),
        &[("range", "bytes=0-3")],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body, NOT_FOUND);
    running.shutdown().await.unwrap();
}
