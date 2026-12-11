use super::route53_xml::{parse_change_info, parse_error_message};
use super::sigv4::{
    build_canonical_query, now_unix_secs, resolve_credentials, sign_request, AwsCredentials,
    SigV4Request, DEFAULT_AWS_REGION, ROUTE53_SERVICE,
};
use super::{Dns01Client, DEFAULT_ROUTE53_API_BASE};
use std::time::{Duration, Instant};

pub(super) const ROUTE53_API_PREFIX: &str = "/2013-04-01";
const DEFAULT_CHANGE_POLL_INTERVAL: Duration = Duration::from_secs(2);
const DEFAULT_CHANGE_SYNC_TIMEOUT: Duration = Duration::from_secs(300);

impl Dns01Client {
    pub(super) fn r53_base_url(&self) -> &str {
        self.config
            .api_base_url
            .as_deref()
            .unwrap_or(DEFAULT_ROUTE53_API_BASE)
    }

    pub(super) fn r53_region(&self) -> &str {
        self.config
            .aws_region
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_AWS_REGION)
    }

    pub(super) fn r53_creds(&self) -> Result<AwsCredentials, String> {
        resolve_credentials(
            self.config.aws_access_key_id.as_deref(),
            self.config.aws_secret_access_key.as_deref(),
            self.config.aws_session_token.as_deref(),
        )
    }

    fn r53_poll_interval(&self) -> Duration {
        self.config
            .change_poll_interval
            .unwrap_or(DEFAULT_CHANGE_POLL_INTERVAL)
    }

    pub(super) async fn r53_wait_insync(
        &self,
        creds: &AwsCredentials,
        change_id: &str,
    ) -> Result<(), String> {
        let deadline = Instant::now() + DEFAULT_CHANGE_SYNC_TIMEOUT;
        let poll_interval = self.r53_poll_interval();
        let path = format!("{ROUTE53_API_PREFIX}/change/{change_id}");
        loop {
            let xml = self
                .r53_request(creds, reqwest::Method::GET, &path, &[], b"", "GetChange")
                .await?;
            let info = parse_change_info(&xml)?;
            if info.status == "INSYNC" {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(format!(
                    "Route53 GetChange {change_id} timed out in status {}",
                    info.status
                ));
            }
            if !poll_interval.is_zero() {
                tokio::time::sleep(poll_interval).await;
            }
        }
    }

    pub(super) async fn r53_request(
        &self,
        creds: &AwsCredentials,
        method: reqwest::Method,
        path: &str,
        query: &[(&str, &str)],
        body: &[u8],
        op: &str,
    ) -> Result<String, String> {
        let base = self.r53_base_url().trim_end_matches('/');
        let host = extract_host_header(base)?;
        let query_str = build_canonical_query(query);
        let url = if query_str.is_empty() {
            format!("{base}{path}")
        } else {
            format!("{base}{path}?{query_str}")
        };
        let signed = sign_request(
            &SigV4Request {
                method: method.as_str(),
                host: &host,
                path,
                query,
                body,
                region: self.r53_region(),
                service: ROUTE53_SERVICE,
            },
            creds,
            now_unix_secs(),
        );
        let mut req = self
            .http
            .request(method, &url)
            .header("host", &host)
            .header("x-amz-date", &signed.amz_date)
            .header("x-amz-content-sha256", &signed.payload_sha256)
            .header("authorization", &signed.authorization);
        if let Some(ref token) = signed.session_token {
            req = req.header("x-amz-security-token", token);
        }
        if !body.is_empty() {
            req = req
                .header("content-type", "application/xml")
                .body(body.to_vec());
        }
        let resp = req
            .send()
            .await
            .map_err(|error| format!("Route53 {op} request failed: {error}"))?;
        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|error| format!("Route53 {op} body read failed: {error}"))?;
        if !status.is_success() {
            return Err(format!(
                "Route53 {op} failed (HTTP {}): {}",
                status.as_u16(),
                parse_error_message(&text)
            ));
        }
        Ok(text)
    }
}

fn extract_host_header(base_url: &str) -> Result<String, String> {
    let uri: hyper::Uri = base_url
        .parse()
        .map_err(|_| format!("invalid Route53 api_base_url: {base_url}"))?;
    let authority = uri
        .authority()
        .ok_or_else(|| format!("Route53 api_base_url missing host: {base_url}"))?;
    Ok(authority.as_str().to_owned())
}
