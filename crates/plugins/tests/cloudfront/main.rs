//! CloudFront 租户客户端对本地替身的端到端用例：请求形状与签名、ETag 并发、参数切换、停用后删除、证书、连接组、清缓存与错误分类。

mod kvs;
mod mock;

use kxed_core::http::StatusCode;
use kxed_plugins::aws_sigv4::AwsCredentials;
use kxed_plugins::cloudfront::{
    CloudFrontClient, CloudFrontErrorKind, ManagedCertificateRequest, TenantSpec, TenantUpdate,
    ValidationTokenHost,
};
use mock::{MockState, Shared, between};
use std::sync::{Arc, Mutex};
use std::time::Duration;

async fn start() -> (CloudFrontClient, Shared) {
    let state: Shared = Arc::new(Mutex::new(MockState::default()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = mock::router(state.clone());
    tokio::spawn(async move {
        serve_router(listener, app).await;
    });
    let client = CloudFrontClient::new(AwsCredentials::new("AKIDEXAMPLE", "secret"))
        .unwrap()
        .with_api_base_url(format!("http://{addr}"))
        .with_intervals(Duration::from_millis(5), Duration::from_millis(5));
    (client, state)
}

pub(crate) async fn serve_router(
    listener: tokio::net::TcpListener,
    router: kxed_core::http::Router,
) {
    use kxed_core::http::{Body, Method, Request, extract::ConnectInfo, header, to_bytes};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let service = router.into_service();
    while let Ok((mut stream, peer)) = listener.accept().await {
        let service = service.clone();
        tokio::spawn(async move {
            let (mut buf, mut tmp) = (Vec::with_capacity(4096), [0u8; 4096]);
            let end = loop {
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    break pos;
                }
                match stream.read(&mut tmp).await {
                    Ok(0) | Err(_) => return,
                    Ok(n) => buf.extend_from_slice(&tmp[..n]),
                }
            };
            let Ok(head) = std::str::from_utf8(&buf[..end]) else {
                return;
            };
            let mut lines = head.split("\r\n");
            let mut parts = lines.next().unwrap_or("").split_whitespace();
            let (Some(m), Some(target)) = (parts.next(), parts.next()) else {
                return;
            };
            let Ok(method) = Method::from_bytes(m.as_bytes()) else {
                return;
            };
            let is_head = method == Method::HEAD;
            let mut builder = Request::builder().method(method).uri(target);
            let (mut content_len, mut chunked) = (0usize, false);
            for line in lines {
                if let Some((k, v)) = line.split_once(':') {
                    let (k, v) = (k.trim(), v.trim());
                    if k.eq_ignore_ascii_case("content-length") {
                        content_len = v.parse().unwrap_or(0);
                    } else if k.eq_ignore_ascii_case("transfer-encoding")
                        && v.to_ascii_lowercase().contains("chunked")
                    {
                        chunked = true;
                    }
                    builder = builder.header(k, v);
                }
            }
            let mut rest = buf[end + 4..].to_vec();
            let body = if chunked {
                let mut decoded = Vec::new();
                loop {
                    let le = loop {
                        if let Some(p) = rest.windows(2).position(|w| w == b"\r\n") {
                            break p;
                        }
                        match stream.read(&mut tmp).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => rest.extend_from_slice(&tmp[..n]),
                        }
                    };
                    let Ok(s) = std::str::from_utf8(&rest[..le]) else {
                        return;
                    };
                    let Ok(sz) =
                        usize::from_str_radix(s.split(';').next().unwrap_or("").trim(), 16)
                    else {
                        return;
                    };
                    rest.drain(..le + 2);
                    if sz == 0 {
                        break;
                    }
                    while rest.len() < sz + 2 {
                        match stream.read(&mut tmp).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => rest.extend_from_slice(&tmp[..n]),
                        }
                    }
                    decoded.extend_from_slice(&rest[..sz]);
                    rest.drain(..sz + 2);
                }
                decoded
            } else {
                while rest.len() < content_len {
                    match stream.read(&mut tmp).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => rest.extend_from_slice(&tmp[..n]),
                    }
                }
                rest.truncate(content_len);
                rest
            };
            let Ok(mut req) = builder.body(Body::from(body)) else {
                return;
            };
            req.extensions_mut().insert(ConnectInfo(peer));
            let res = service.call(req).await;
            let status = res.status();
            let headers = res.headers().clone();
            let body_bytes = to_bytes(res.into_body(), usize::MAX)
                .await
                .unwrap_or_default();
            let mut out = format!(
                "HTTP/1.1 {} {}\r\n",
                status.as_u16(),
                status.canonical_reason().unwrap_or("")
            )
            .into_bytes();
            let mut has_len = false;
            for (k, v) in &headers {
                if k == header::TRANSFER_ENCODING || k == header::CONNECTION {
                    continue;
                }
                if k == header::CONTENT_LENGTH {
                    has_len = true;
                }
                out.extend_from_slice(k.as_str().as_bytes());
                out.extend_from_slice(b": ");
                out.extend_from_slice(v.as_bytes());
                out.extend_from_slice(b"\r\n");
            }
            if !has_len && status != StatusCode::NO_CONTENT && status != StatusCode::NOT_MODIFIED {
                out.extend_from_slice(
                    format!("content-length: {}\r\n", body_bytes.len()).as_bytes(),
                );
            }
            out.extend_from_slice(b"connection: close\r\n\r\n");
            if !is_head {
                out.extend_from_slice(&body_bytes);
            }
            let _ = stream.write_all(&out).await;
            let _ = stream.shutdown().await;
        });
    }
}

fn spec() -> TenantSpec {
    TenantSpec::new("EDIST", "site-a", ["lp.example.com"])
        .with_connection_group("cg-1")
        .with_parameter("website_code", "w1")
        .with_parameter("release_code", "r1")
        .with_managed_certificate(ManagedCertificateRequest {
            primary_domain: "lp.example.com".to_owned(),
            validation_token_host: ValidationTokenHost::CloudFront,
        })
        .with_tag("owner", "gw-websites:d1")
}

#[tokio::test]
async fn creating_a_tenant_sends_a_signed_xml_request_and_reads_back_the_tenant() {
    let (client, state) = start().await;
    let (tenant, etag) = client.create_tenant(&spec()).await.unwrap();
    assert_eq!(tenant.id, "dt-site-a");
    assert_eq!(tenant.parameter("release_code"), Some("r1"));
    assert_eq!(tenant.domains[0].domain, "lp.example.com");
    assert_eq!(etag.0, "E1");

    let guard = state.lock().unwrap();
    let (method, _, headers, body) = &guard.requests[0];
    assert_eq!(method, "POST");
    let auth = &headers["authorization"];
    assert!(
        auth.starts_with("AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/"),
        "{auth}"
    );
    assert!(
        auth.contains("/us-east-1/cloudfront/aws4_request"),
        "{auth}"
    );
    assert!(body.contains("xmlns=\"http://cloudfront.amazonaws.com/doc/2020-05-31/\""));
    assert!(body.contains("<Domains><member><Domain>lp.example.com</Domain></member></Domains>"));
    assert!(body.contains("<Parameters><member><Name>website_code</Name><Value>w1</Value></member><member><Name>release_code</Name><Value>r1</Value></member></Parameters>"));
    assert!(body.contains("<ManagedCertificateRequest><PrimaryDomainName>lp.example.com</PrimaryDomainName><ValidationTokenHost>cloudfront</ValidationTokenHost></ManagedCertificateRequest>"));
    assert!(body.contains("<OnDomainTakeover>reject</OnDomainTakeover>"));
    assert!(body.contains(
        "<Tags><Items><Tag><Key>owner</Key><Value>gw-websites:d1</Value></Tag></Items></Tags>"
    ));
}

#[tokio::test]
async fn switching_parameters_keeps_other_keys_and_retries_a_stale_etag() {
    let (client, state) = start().await;
    let (tenant, _) = client.create_tenant(&spec()).await.unwrap();
    state.lock().unwrap().bump_etag_before_put = 1;

    let (updated, etag) = client
        .set_tenant_parameters(&tenant.id, &[("release_code", "r2")])
        .await
        .unwrap();
    assert_eq!(updated.parameter("release_code"), Some("r2"));
    assert_eq!(updated.parameter("website_code"), Some("w1"));
    assert_eq!(
        updated.domains.len(),
        1,
        "domains are resubmitted, not dropped"
    );
    assert_eq!(etag.0, "E3");
    let guard = state.lock().unwrap();
    let puts: Vec<_> = guard.requests.iter().filter(|r| r.0 == "PUT").collect();
    assert_eq!(
        puts.len(),
        2,
        "first PUT hits a stale ETag, the second succeeds"
    );
    assert_eq!(puts[0].2["if-match"], "E1");
    assert_eq!(puts[1].2["if-match"], "E2");
}

#[tokio::test]
async fn attaching_an_issued_certificate_sets_customizations_and_later_updates_keep_it() {
    let (client, state) = start().await;
    let (tenant, _) = client.create_tenant(&spec()).await.unwrap();
    assert_eq!(tenant.certificate_arn, None);
    let cert = client.get_managed_certificate(&tenant.id).await.unwrap();
    let arn = cert.certificate_arn.unwrap();

    let (attached, _) = client
        .modify_tenant(&tenant.id, &TenantUpdate::default().certificate(&arn))
        .await
        .unwrap();
    assert_eq!(attached.certificate_arn.as_deref(), Some(arn.as_str()));
    let expected =
        format!("<Customizations><Certificate><Arn>{arn}</Arn></Certificate></Customizations>");
    let first_put = state.lock().unwrap().requests.last().unwrap().3.clone();
    assert!(first_put.contains(&expected), "{first_put}");
    assert!(
        first_put.contains("<Domains><member><Domain>lp.example.com</Domain></member></Domains>"),
        "update preserves domains in <member>: {first_put}"
    );
    assert!(
        first_put.contains("<Parameters><member><Name>website_code</Name><Value>w1</Value></member><member><Name>release_code</Name><Value>r1</Value></member></Parameters>"),
        "update preserves parameters in <member>: {first_put}"
    );

    let (switched, _) = client
        .set_tenant_parameters(&tenant.id, &[("release_code", "r2")])
        .await
        .unwrap();
    assert_eq!(switched.certificate_arn.as_deref(), Some(arn.as_str()));
    assert_eq!(switched.domains.len(), 1);
    assert_eq!(switched.domains[0].domain, "lp.example.com");
    let second_put = state.lock().unwrap().requests.last().unwrap().3.clone();
    assert!(
        second_put.contains(&expected),
        "certificate is resubmitted: {second_put}"
    );
    assert!(
        second_put.contains("<Domains><member><Domain>lp.example.com</Domain></member></Domains>"),
        "domains are resubmitted in <member>: {second_put}"
    );
    assert!(
        second_put.contains("<Parameters><member><Name>website_code</Name><Value>w1</Value></member><member><Name>release_code</Name><Value>r2</Value></member></Parameters>"),
        "updated parameters use <member>: {second_put}"
    );
}

#[tokio::test]
async fn an_explicit_update_with_a_stale_etag_reports_a_conflict() {
    let (client, _) = start().await;
    let (tenant, _) = client.create_tenant(&spec()).await.unwrap();
    let stale = kxed_plugins::cloudfront::CloudFrontETag("E0".to_owned());
    let error = client
        .update_tenant(&tenant, &stale, &TenantUpdate::default().enabled(false))
        .await
        .unwrap_err();
    assert_eq!(error.kind(), CloudFrontErrorKind::Conflict);
    assert_eq!(error.code(), "cloudfront_conflict");
    assert!(error.is_stale_etag());
    assert_eq!(error.request_id(), Some("req-PreconditionFailed"));
}

#[tokio::test]
async fn deleting_requires_a_disabled_tenant_and_the_helper_disables_waits_and_deletes() {
    let (client, state) = start().await;
    let (tenant, etag) = client.create_tenant(&spec()).await.unwrap();
    let error = client.delete_tenant(&tenant.id, &etag).await.unwrap_err();
    assert_eq!(error.aws_code(), Some("ResourceNotDisabled"));

    client
        .disable_and_delete_tenant(&tenant.id, Duration::from_secs(5))
        .await
        .unwrap();
    assert!(state.lock().unwrap().tenants.is_empty());
    assert!(
        client
            .get_tenant_by_domain("lp.example.com")
            .await
            .unwrap()
            .is_none()
    );
    client
        .disable_and_delete_tenant(&tenant.id, Duration::from_secs(5))
        .await
        .expect("deleting a missing tenant is a no-op");
}

#[tokio::test]
async fn certificate_connection_group_and_invalidation_round_trip() {
    let (client, state) = start().await;
    let (tenant, _) = client.create_tenant(&spec()).await.unwrap();
    let (found, _) = client
        .get_tenant_by_domain("lp.example.com")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found.id, tenant.id);

    let cert = client.get_managed_certificate(&tenant.id).await.unwrap();
    assert_eq!(cert.status, "pending-validation");
    assert!(!cert.is_issued());
    assert_eq!(
        cert.validation_token_host,
        Some(ValidationTokenHost::CloudFront)
    );
    assert_eq!(cert.validation_tokens[0].domain, "lp.example.com");

    let (group, _) = client.get_connection_group("cg-1").await.unwrap();
    assert_eq!(group.routing_endpoint, "d1abcdef.cloudfront.net");

    let paths = vec!["/*".to_owned()];
    let invalidation = client
        .create_tenant_invalidation(&tenant.id, &paths, "deploy-42")
        .await
        .unwrap();
    assert!(!invalidation.is_completed());
    let done = client
        .wait_invalidation(&tenant.id, &invalidation.id, Duration::from_secs(5))
        .await
        .unwrap();
    assert!(done.is_completed());
    let guard = state.lock().unwrap();
    let body = &guard
        .requests
        .iter()
        .find(|r| r.1.ends_with("/invalidation"))
        .unwrap()
        .3;
    assert_eq!(
        between(body, "<CallerReference>", "</CallerReference>"),
        ["deploy-42"]
    );
    assert!(body.contains("<Paths><Items><Path>/*</Path></Items><Quantity>1</Quantity></Paths>"));
}

#[tokio::test]
async fn throttling_is_retried_and_other_errors_keep_the_aws_code() {
    let (client, state) = start().await;
    state.lock().unwrap().throttle_next = 2;
    client
        .create_tenant(&spec())
        .await
        .expect("retried past throttling");
    assert_eq!(state.lock().unwrap().requests.len(), 3);

    state.lock().unwrap().throttle_next = 10;
    let error = client.get_tenant("dt-site-a").await.unwrap_err();
    assert_eq!(error.kind(), CloudFrontErrorKind::RateLimited);
    assert_eq!(error.aws_code(), Some("Throttling"));

    state.lock().unwrap().throttle_next = 0;
    let missing = client.get_tenant("nope").await.unwrap_err();
    assert_eq!(missing.code(), "cloudfront_not_found");
    assert_eq!(missing.aws_code(), Some("EntityNotFound"));
    let _ = StatusCode::OK;
}

#[tokio::test]
async fn list_tenants_and_verify_dns_use_aws_list_element_names() {
    let (client, _) = start().await;
    let multi = TenantSpec::new("EDIST", "site-multi", ["a.example.com", "b.example.com"])
        .with_connection_group("cg-1")
        .with_parameter("release_code", "r1");
    let (tenant, _) = client.create_tenant(&multi).await.unwrap();
    assert_eq!(tenant.domains.len(), 2);

    let listed = client
        .list_all_tenants(&kxed_plugins::cloudfront::TenantFilter::default())
        .await
        .unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].0.domains.len(), 2);
    assert_eq!(listed[0].0.domains[0].domain, "a.example.com");
    assert_eq!(listed[0].0.domains[1].domain, "b.example.com");

    let checks = client
        .verify_dns_configuration(&tenant.id, None)
        .await
        .unwrap();
    assert_eq!(checks.len(), 2);
    assert!(checks.iter().all(|c| c.is_valid()));
}
