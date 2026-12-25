//! 本地 CloudFront 替身：按官方 REST-XML 形状回应租户、证书、连接组与清缓存请求，并记下收到的请求。

use kxed_core::http::body::Bytes;
use kxed_core::http::extract::{Path, Query, State};
use kxed_core::http::response::{IntoResponse, Response};
use kxed_core::http::{HeaderMap, Router, StatusCode, get, post};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug)]
pub struct MockTenant {
    pub id: String,
    pub name: String,
    pub domains: Vec<String>,
    pub parameters: Vec<(String, String)>,
    pub enabled: bool,
    pub version: u32,
    pub pending_reads: u32,
    pub certificate_arn: Option<String>,
}

#[derive(Default)]
pub struct MockState {
    pub tenants: HashMap<String, MockTenant>,
    pub requests: Vec<(String, String, HashMap<String, String>, String)>,
    pub throttle_next: u32,
    pub bump_etag_before_put: u32,
    pub invalidation_polls: u32,
}

pub type Shared = Arc<Mutex<MockState>>;

pub fn router(state: Shared) -> Router {
    Router::new()
        .route(
            "/2020-05-31/distribution-tenant",
            post(create).get(by_domain),
        )
        .route("/2020-05-31/distribution-tenants", post(list_tenants))
        .route("/2020-05-31/verify-dns-configuration", post(verify_dns))
        .route(
            "/2020-05-31/distribution-tenant/{id}",
            get(read).put(update).delete(remove),
        )
        .route(
            "/2020-05-31/distribution-tenant/{id}/invalidation",
            post(invalidate),
        )
        .route(
            "/2020-05-31/distribution-tenant/{id}/invalidation/{inv}",
            get(invalidation_status),
        )
        .route("/2020-05-31/managed-certificate/{id}", get(certificate))
        .route("/2020-05-31/connection-group/{id}", get(connection_group))
        .with_state(state)
}

fn record(
    state: &Shared,
    method: &str,
    path: &str,
    headers: &HeaderMap,
    body: &str,
) -> Option<Response> {
    let mut guard = state.lock().unwrap();
    let headers = headers
        .iter()
        .map(|(k, v)| (k.as_str().to_owned(), v.to_str().unwrap_or("").to_owned()))
        .collect();
    guard
        .requests
        .push((method.to_owned(), path.to_owned(), headers, body.to_owned()));
    if guard.throttle_next > 0 {
        guard.throttle_next -= 1;
        return Some(error(
            StatusCode::BAD_REQUEST,
            "Throttling",
            "Rate exceeded",
        ));
    }
    None
}

pub fn error(status: StatusCode, code: &str, message: &str) -> Response {
    let body = format!(
        "<?xml version=\"1.0\"?><ErrorResponse xmlns=\"http://cloudfront.amazonaws.com/doc/2020-05-31/\"><Error><Type>Sender</Type><Code>{code}</Code><Message>{message}</Message></Error><RequestId>req-{code}</RequestId></ErrorResponse>"
    );
    (status, [("content-type", "text/xml")], body).into_response()
}

fn tenant_xml(tenant: &MockTenant, deployed: bool) -> String {
    let domains: String = tenant
        .domains
        .iter()
        .map(|d| format!("<member><Domain>{d}</Domain><Status>active</Status></member>"))
        .collect();
    let params: String = tenant
        .parameters
        .iter()
        .map(|(k, v)| format!("<member><Name>{k}</Name><Value>{v}</Value></member>"))
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><DistributionTenant><Arn>arn:aws:cloudfront::1:distribution-tenant/{id}</Arn><ConnectionGroupId>cg-1</ConnectionGroupId>{customizations}<DistributionId>EDIST</DistributionId><Domains>{domains}</Domains><Enabled>{enabled}</Enabled><Id>{id}</Id><Name>{name}</Name><Parameters>{params}</Parameters><Status>{status}</Status></DistributionTenant>",
        customizations = tenant
            .certificate_arn
            .as_ref()
            .map(|arn| format!(
                "<Customizations><Certificate><Arn>{arn}</Arn></Certificate></Customizations>"
            ))
            .unwrap_or_default(),
        id = tenant.id,
        name = tenant.name,
        enabled = tenant.enabled,
        status = if deployed { "Deployed" } else { "InProgress" },
    )
}

fn tenant_response(status: StatusCode, tenant: &MockTenant, deployed: bool) -> Response {
    (
        status,
        [("etag", format!("E{}", tenant.version))],
        tenant_xml(tenant, deployed),
    )
        .into_response()
}

pub fn between<'a>(text: &'a str, open: &str, close: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find(open) {
        let after = &rest[start + open.len()..];
        let Some(end) = after.find(close) else { break };
        out.push(&after[..end]);
        rest = &after[end + close.len()..];
    }
    out
}

fn domains_of(body: &str) -> Vec<String> {
    between(body, "<Domains>", "</Domains>")
        .into_iter()
        .flat_map(|section| between(section, "<member>", "</member>"))
        .filter_map(|m| between(m, "<Domain>", "</Domain>").first().copied())
        .map(str::to_owned)
        .collect()
}

fn params_of(body: &str) -> Vec<(String, String)> {
    between(body, "<Parameters>", "</Parameters>")
        .into_iter()
        .flat_map(|section| between(section, "<member>", "</member>"))
        .map(|p| {
            (
                between(p, "<Name>", "</Name>")[0].to_owned(),
                between(p, "<Value>", "</Value>")[0].to_owned(),
            )
        })
        .collect()
}

async fn create(State(state): State<Shared>, headers: HeaderMap, body: Bytes) -> Response {
    let body = String::from_utf8_lossy(&body).into_owned();
    if let Some(r) = record(&state, "POST", "/distribution-tenant", &headers, &body) {
        return r;
    }
    let name = between(&body, "<Name>", "</Name>")[0].to_string();
    let tenant = MockTenant {
        id: format!("dt-{name}"),
        name,
        domains: domains_of(&body),
        parameters: params_of(&body),
        enabled: body.contains("<Enabled>true</Enabled>"),
        version: 1,
        pending_reads: 0,
        certificate_arn: None,
    };
    let response = tenant_response(StatusCode::CREATED, &tenant, false);
    state
        .lock()
        .unwrap()
        .tenants
        .insert(tenant.id.clone(), tenant);
    response
}

async fn by_domain(
    State(state): State<Shared>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    if let Some(r) = record(&state, "GET", "/distribution-tenant?domain", &headers, "") {
        return r;
    }
    let domain = query.get("domain").cloned().unwrap_or_default();
    let guard = state.lock().unwrap();
    match guard.tenants.values().find(|t| t.domains.contains(&domain)) {
        Some(tenant) => tenant_response(StatusCode::OK, tenant, true),
        None => error(StatusCode::NOT_FOUND, "EntityNotFound", "no tenant"),
    }
}

async fn read(State(state): State<Shared>, headers: HeaderMap, Path(id): Path<String>) -> Response {
    if let Some(r) = record(
        &state,
        "GET",
        &format!("/distribution-tenant/{id}"),
        &headers,
        "",
    ) {
        return r;
    }
    let mut guard = state.lock().unwrap();
    let Some(tenant) = guard.tenants.get_mut(&id) else {
        return error(StatusCode::NOT_FOUND, "EntityNotFound", "no tenant");
    };
    let deployed = tenant.pending_reads == 0;
    tenant.pending_reads = tenant.pending_reads.saturating_sub(1);
    let tenant = tenant.clone();
    if guard.bump_etag_before_put > 0 {
        guard.bump_etag_before_put -= 1;
        guard.tenants.get_mut(&id).unwrap().version += 1;
    }
    tenant_response(StatusCode::OK, &tenant, deployed)
}

async fn update(
    State(state): State<Shared>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let body = String::from_utf8_lossy(&body).into_owned();
    if let Some(r) = record(
        &state,
        "PUT",
        &format!("/distribution-tenant/{id}"),
        &headers,
        &body,
    ) {
        return r;
    }
    let mut guard = state.lock().unwrap();
    let Some(tenant) = guard.tenants.get_mut(&id) else {
        return error(StatusCode::NOT_FOUND, "EntityNotFound", "no tenant");
    };
    let expected = format!("E{}", tenant.version);
    if headers.get("if-match").and_then(|v| v.to_str().ok()) != Some(expected.as_str()) {
        return error(
            StatusCode::PRECONDITION_FAILED,
            "PreconditionFailed",
            "stale ETag",
        );
    }
    tenant.parameters = params_of(&body);
    tenant.domains = domains_of(&body);
    tenant.enabled = body.contains("<Enabled>true</Enabled>");
    tenant.certificate_arn = between(&body, "<Certificate><Arn>", "</Arn>")
        .first()
        .map(|arn| (*arn).to_owned());
    tenant.version += 1;
    tenant.pending_reads = 1;
    tenant_response(StatusCode::OK, &tenant.clone(), false)
}

async fn remove(
    State(state): State<Shared>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Some(r) = record(
        &state,
        "DELETE",
        &format!("/distribution-tenant/{id}"),
        &headers,
        "",
    ) {
        return r;
    }
    let mut guard = state.lock().unwrap();
    let Some(tenant) = guard.tenants.get(&id) else {
        return error(StatusCode::NOT_FOUND, "EntityNotFound", "no tenant");
    };
    if tenant.enabled {
        return error(StatusCode::CONFLICT, "ResourceNotDisabled", "disable first");
    }
    if headers.get("if-match").and_then(|v| v.to_str().ok())
        != Some(format!("E{}", tenant.version).as_str())
    {
        return error(
            StatusCode::PRECONDITION_FAILED,
            "PreconditionFailed",
            "stale ETag",
        );
    }
    guard.tenants.remove(&id);
    StatusCode::NO_CONTENT.into_response()
}

async fn invalidate(
    State(state): State<Shared>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let body = String::from_utf8_lossy(&body).into_owned();
    if let Some(r) = record(
        &state,
        "POST",
        &format!("/distribution-tenant/{id}/invalidation"),
        &headers,
        &body,
    ) {
        return r;
    }
    state.lock().unwrap().invalidation_polls = 1;
    (
        StatusCode::CREATED,
        "<Invalidation><CreateTime>2026-12-19T00:00:00Z</CreateTime><Id>I1</Id><InvalidationBatch><CallerReference>x</CallerReference><Paths><Items><Path>/*</Path></Items><Quantity>1</Quantity></Paths></InvalidationBatch><Status>InProgress</Status></Invalidation>",
    )
        .into_response()
}

async fn invalidation_status(
    State(state): State<Shared>,
    headers: HeaderMap,
    Path((id, inv)): Path<(String, String)>,
) -> Response {
    if let Some(r) = record(
        &state,
        "GET",
        &format!("/distribution-tenant/{id}/invalidation/{inv}"),
        &headers,
        "",
    ) {
        return r;
    }
    let mut guard = state.lock().unwrap();
    let status = if guard.invalidation_polls > 0 {
        guard.invalidation_polls -= 1;
        "InProgress"
    } else {
        "Completed"
    };
    format!("<Invalidation><Id>{inv}</Id><Status>{status}</Status></Invalidation>").into_response()
}

async fn certificate(
    State(state): State<Shared>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Some(r) = record(
        &state,
        "GET",
        &format!("/managed-certificate/{id}"),
        &headers,
        "",
    ) {
        return r;
    }
    "<ManagedCertificateDetails><CertificateArn>arn:aws:acm:us-east-1:1:certificate/c</CertificateArn><CertificateStatus>pending-validation</CertificateStatus><ValidationTokenDetails><member><Domain>lp.example.com</Domain><RedirectFrom>lp.example.com/.well-known/pki-validation/a.txt</RedirectFrom><RedirectTo>validation.us-east-1.acm-validations.aws/1/a.txt</RedirectTo></member></ValidationTokenDetails><ValidationTokenHost>cloudfront</ValidationTokenHost></ManagedCertificateDetails>".into_response()
}

async fn list_tenants(State(state): State<Shared>, headers: HeaderMap, body: Bytes) -> Response {
    let body = String::from_utf8_lossy(&body).into_owned();
    if let Some(r) = record(&state, "POST", "/distribution-tenants", &headers, &body) {
        return r;
    }
    let guard = state.lock().unwrap();
    let items: String = guard
        .tenants
        .values()
        .map(|t| {
            let domains: String = t
                .domains
                .iter()
                .map(|d| format!("<member><Domain>{d}</Domain><Status>active</Status></member>"))
                .collect();
            format!(
                "<DistributionTenantSummary><Id>{}</Id><DistributionId>EDIST</DistributionId><Name>{}</Name><Domains>{domains}</Domains><ETag>E{}</ETag><Enabled>{}</Enabled><Status>Deployed</Status></DistributionTenantSummary>",
                t.id, t.name, t.version, t.enabled
            )
        })
        .collect();
    format!("<ListDistributionTenantsResult><DistributionTenantList>{items}</DistributionTenantList></ListDistributionTenantsResult>").into_response()
}

async fn verify_dns(State(state): State<Shared>, headers: HeaderMap, body: Bytes) -> Response {
    let body = String::from_utf8_lossy(&body).into_owned();
    if let Some(r) = record(&state, "POST", "/verify-dns-configuration", &headers, &body) {
        return r;
    }
    let id = between(&body, "<Identifier>", "</Identifier>")[0];
    let guard = state.lock().unwrap();
    let Some(tenant) = guard.tenants.get(id) else {
        return error(StatusCode::NOT_FOUND, "EntityNotFound", "no tenant");
    };
    let items: String = tenant
        .domains
        .iter()
        .map(|d| format!("<DnsConfiguration><Domain>{d}</Domain><Status>valid-configuration</Status></DnsConfiguration>"))
        .collect();
    format!("<VerifyDnsConfigurationResult><DnsConfigurationList>{items}</DnsConfigurationList></VerifyDnsConfigurationResult>").into_response()
}

async fn connection_group(
    State(state): State<Shared>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Some(r) = record(
        &state,
        "GET",
        &format!("/connection-group/{id}"),
        &headers,
        "",
    ) {
        return r;
    }
    (
        [("etag", "EG1")],
        format!("<ConnectionGroup><Enabled>true</Enabled><Id>{id}</Id><Name>websites</Name><RoutingEndpoint>d1abcdef.cloudfront.net</RoutingEndpoint><Status>Deployed</Status></ConnectionGroup>"),
    )
        .into_response()
}
