//! 用 AWS 官方 aws-sig-v4-test-suite 的向量校验通用 SigV4 签名器。

use kxed_plugins::aws_sigv4::{
    AwsCredentials, AwsSigV4Body, AwsSigV4Error, AwsSigV4Options, AwsSigV4Request, AwsSigV4Scope,
    AwsSigner, sign,
};

const SUITE_SECRET: &str = "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY";
const SUITE_TIME: i64 = 1_440_938_160;
const SCOPE: AwsSigV4Scope<'static> = AwsSigV4Scope {
    region: "us-east-1",
    service: "service",
};
const NO_CONTENT_HEADER: AwsSigV4Options = AwsSigV4Options {
    content_sha256_header: false,
};

fn suite_credentials() -> AwsCredentials {
    AwsCredentials::new("AKIDEXAMPLE", SUITE_SECRET)
}

fn signature_of(
    request: &AwsSigV4Request<'_>,
    credentials: &AwsCredentials,
    options: AwsSigV4Options,
) -> kxed_plugins::aws_sigv4::AwsSigV4Headers {
    sign(request, SCOPE, credentials, SUITE_TIME, options).expect("sign")
}

#[test]
fn suite_get_vanilla() {
    let signed = signature_of(
        &AwsSigV4Request {
            method: "GET",
            url: "https://example.amazonaws.com/",
            headers: &[],
            body: AwsSigV4Body::Bytes(b""),
        },
        &suite_credentials(),
        NO_CONTENT_HEADER,
    );
    assert_eq!(signed.amz_date, "20150830T123600Z");
    assert_eq!(signed.signed_headers, "host;x-amz-date");
    assert_eq!(
        signed.signature,
        "5fa00fa31553b73ebf1942676e86291e8372ff2a2260956d9b8aae1d763fbf31"
    );
    assert!(signed.authorization.starts_with(
        "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20150830/us-east-1/service/aws4_request, "
    ));
}

#[test]
fn suite_query_parameters_are_sorted_by_name() {
    let signed = signature_of(
        &AwsSigV4Request {
            method: "GET",
            url: "https://example.amazonaws.com/?Param2=value2&Param1=value1",
            headers: &[],
            body: AwsSigV4Body::Bytes(b""),
        },
        &suite_credentials(),
        NO_CONTENT_HEADER,
    );
    assert_eq!(
        signed.signature,
        "b97d918cfa904a5beff61c982a1b6f458b799221646efd99d3219ec94cdf2500"
    );
}

#[test]
fn suite_session_token_is_signed_and_returned() {
    let token = "6e86291e8372ff2a2260956d9b8aae1d763fbf315fa00fa31553b73ebf194267";
    let credentials = suite_credentials().with_session_token(token);
    let signed = signature_of(
        &AwsSigV4Request {
            method: "GET",
            url: "https://example.amazonaws.com/",
            headers: &[],
            body: AwsSigV4Body::Sha256Hex(
                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            ),
        },
        &credentials,
        NO_CONTENT_HEADER,
    );
    assert_eq!(
        signed.signed_headers,
        "host;x-amz-date;x-amz-security-token"
    );
    assert_eq!(signed.security_token.as_deref(), Some(token));
    assert_eq!(
        signed.signature,
        "07ec1639c89043aa0e3e2de82b96708f198cceab042d4a97044c66dd9f74e7f8"
    );
    assert!(
        signed
            .header_pairs()
            .contains(&("x-amz-security-token", token.to_owned()))
    );
}

#[test]
fn suite_extra_headers_are_sorted_and_signed() {
    let signed = signature_of(
        &AwsSigV4Request {
            method: "POST",
            url: "https://example.amazonaws.com/",
            headers: &[("My-Header1", "value1")],
            body: AwsSigV4Body::Bytes(b""),
        },
        &suite_credentials(),
        NO_CONTENT_HEADER,
    );
    assert_eq!(signed.signed_headers, "host;my-header1;x-amz-date");
    assert_eq!(
        signed.signature,
        "c5410059b04c1ee005303aed430f6e6645f61f4dc9e1461ec8f8916fdf18852c"
    );
}

#[test]
fn suite_post_body_with_content_sha256_header() {
    let signed = signature_of(
        &AwsSigV4Request {
            method: "POST",
            url: "https://example.amazonaws.com/",
            headers: &[
                ("Content-Type", "application/x-www-form-urlencoded"),
                ("Content-Length", "13"),
            ],
            body: AwsSigV4Body::Bytes(b"Param1=value1"),
        },
        &suite_credentials(),
        AwsSigV4Options::default(),
    );
    assert_eq!(
        signed.content_sha256,
        "9095672bbd1f56dfc5b65f3e153adc8731a4a654192329106275f4c7b24d0b6e"
    );
    assert_eq!(
        signed.signed_headers,
        "content-length;content-type;host;x-amz-content-sha256;x-amz-date"
    );
    assert_eq!(
        signed.signature,
        "d3875051da38690788ef43de4db0d8f280229d82040bfac253562e56c3f20e0b"
    );
    assert!(
        signed
            .header_pairs()
            .iter()
            .any(|(name, _)| *name == "x-amz-content-sha256")
    );
}

#[test]
fn signer_rejects_reserved_headers_and_bad_body_hash() {
    let credentials = suite_credentials();
    let reserved = sign(
        &AwsSigV4Request {
            method: "GET",
            url: "https://example.amazonaws.com/",
            headers: &[("X-Amz-Date", "20150830T123600Z")],
            body: AwsSigV4Body::Bytes(b""),
        },
        SCOPE,
        &credentials,
        SUITE_TIME,
        AwsSigV4Options::default(),
    );
    assert!(matches!(reserved, Err(AwsSigV4Error::Header(_))));
    let bad_hash = sign(
        &AwsSigV4Request {
            method: "GET",
            url: "https://example.amazonaws.com/",
            headers: &[],
            body: AwsSigV4Body::Sha256Hex("ABC"),
        },
        SCOPE,
        &credentials,
        SUITE_TIME,
        AwsSigV4Options::default(),
    );
    assert!(matches!(bad_hash, Err(AwsSigV4Error::BodyHash(_))));
}

#[test]
fn credentials_debug_never_prints_secrets() {
    let credentials = suite_credentials().with_session_token("tok-123");
    let debug = format!(
        "{credentials:?} {:?}",
        AwsSigner::new(credentials.clone(), "us-east-1", "iam")
    );
    assert!(!debug.contains(SUITE_SECRET), "{debug}");
    assert!(!debug.contains("tok-123"), "{debug}");
    assert!(!debug.contains("AKIDEXAMPLE"), "{debug}");
}

#[tokio::test]
async fn signed_reqwest_request_carries_signature_headers_and_body() {
    use axum::http::HeaderMap;
    use axum::routing::post;
    use std::sync::{Arc, Mutex};

    let seen: Arc<Mutex<Option<(HeaderMap, String)>>> = Arc::default();
    let sink = seen.clone();
    let app = axum::Router::new().route(
        "/2020-05-31/distribution/E1/invalidation",
        post(move |headers: HeaderMap, body: String| {
            let sink = sink.clone();
            async move {
                *sink.lock().unwrap() = Some((headers, body));
                "ok"
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let signer = AwsSigner::new(
        suite_credentials().with_session_token("tok-123"),
        "us-east-1",
        "cloudfront",
    );
    let response = signer
        .request(
            &reqwest::Client::new(),
            reqwest::Method::POST,
            &format!("http://{addr}/2020-05-31/distribution/E1/invalidation"),
            &[("content-type", "application/xml")],
            b"<InvalidationBatch/>".to_vec(),
        )
        .expect("signed")
        .send()
        .await
        .expect("send");
    assert!(response.status().is_success());
    let (headers, body) = seen.lock().unwrap().clone().expect("request seen");
    assert_eq!(body, "<InvalidationBatch/>");
    let auth = headers["authorization"].to_str().unwrap();
    assert!(
        auth.starts_with("AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/"),
        "{auth}"
    );
    assert!(
        auth.contains("/us-east-1/cloudfront/aws4_request"),
        "{auth}"
    );
    assert!(
        auth.contains("content-type;host;x-amz-content-sha256;x-amz-date;x-amz-security-token"),
        "{auth}"
    );
    assert_eq!(headers["x-amz-security-token"], "tok-123");
    assert_eq!(headers["content-type"], "application/xml");
    assert!(headers.contains_key("x-amz-date"));
}
