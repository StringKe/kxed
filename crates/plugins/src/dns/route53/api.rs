use super::super::DnsError;
use super::super::record::{candidate_zones, normalize_name};
use super::Route53Dns;
use super::xml::{
    Change, Rrset, build_change_batch, ensure_trailing_dot, parse_change_info, parse_error,
    parse_hosted_zones, parse_rrsets,
};
use reqwest::Method;
use std::time::Instant;

const API_PREFIX: &str = "/2013-04-01";
pub(super) const DEFAULT_BASE_URL: &str = "https://route53.amazonaws.com";

impl Route53Dns {
    async fn call(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<String>,
        op: &str,
    ) -> Result<String, DnsError> {
        let base = self
            .config
            .api_base_url
            .as_deref()
            .unwrap_or(DEFAULT_BASE_URL)
            .trim_end_matches('/');
        let mut url = url::Url::parse(&format!("{base}{API_PREFIX}{path}"))
            .map_err(|e| DnsError::Invalid(format!("invalid Route53 api_base_url: {e}")))?;
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query.iter().copied());
        }
        let headers: &[(&str, &str)] = if body.is_some() {
            &[("content-type", "application/xml")]
        } else {
            &[]
        };
        let response = self
            .signer
            .request(
                &self.http,
                method,
                url.as_str(),
                headers,
                body.map(String::into_bytes).unwrap_or_default(),
            )?
            .send()
            .await
            .map_err(|e| DnsError::Unavailable(format!("Route53 {op} request failed: {e}")))?;
        let status = response.status();
        let text = response
            .text()
            .await
            .map_err(|e| DnsError::Unavailable(format!("Route53 {op} body read failed: {e}")))?;
        if status.is_success() {
            return Ok(text);
        }
        let (code, detail) = parse_error(&text);
        let message = format!("Route53 {op} failed (HTTP {}): {detail}", status.as_u16());
        Err(match (status.as_u16(), code.as_deref()) {
            (401 | 403, _) => DnsError::Denied(message),
            (_, Some("InvalidChangeBatch")) if detail.contains("already exists") => {
                DnsError::Conflict(message)
            }
            (_, Some("Throttling" | "PriorRequestNotComplete")) | (500..=599, _) => {
                DnsError::Unavailable(message)
            }
            _ => DnsError::Failed(message),
        })
    }

    pub(super) async fn resolve_zone(
        &self,
        override_zone: Option<&str>,
        name: &str,
    ) -> Result<String, DnsError> {
        if let Some(zone) = override_zone.or(self.config.hosted_zone_id.as_deref()) {
            return Ok(super::xml::strip_prefix(zone, "/hostedzone/"));
        }
        for candidate in candidate_zones(name) {
            let xml = self
                .call(
                    Method::GET,
                    "/hostedzonesbyname",
                    &[("dnsname", &candidate), ("maxitems", "100")],
                    None,
                    "ListHostedZonesByName",
                )
                .await?;
            let zones = parse_hosted_zones(&xml);
            let matches = |z: &&super::xml::HostedZoneEntry| {
                name == z.name || name.strip_suffix(&z.name).is_some_and(|p| p.ends_with('.'))
            };
            let found = zones
                .iter()
                .filter(|z| !z.private_zone)
                .filter(matches)
                .max_by_key(|z| z.name.len())
                .or_else(|| zones.iter().filter(matches).max_by_key(|z| z.name.len()));
            if let Some(zone) = found {
                return Ok(zone.id.clone());
            }
        }
        Err(DnsError::NotFound(format!(
            "Route53 hosted zone not found for {name}"
        )))
    }

    pub(super) async fn list_name(
        &self,
        zone: &str,
        name: &str,
        record_type: Option<&str>,
    ) -> Result<Vec<Rrset>, DnsError> {
        let dotted = ensure_trailing_dot(name);
        let mut query = vec![("name", dotted.as_str()), ("maxitems", "100")];
        if let Some(record_type) = record_type {
            query.push(("type", record_type));
        }
        let xml = self
            .call(
                Method::GET,
                &format!("/hostedzone/{zone}/rrset"),
                &query,
                None,
                "ListResourceRecordSets",
            )
            .await?;
        Ok(parse_rrsets(&xml)
            .into_iter()
            .filter(|r| normalize_name(&r.name) == name)
            .filter(|r| record_type.is_none_or(|t| r.record_type == t))
            .collect())
    }

    pub(super) async fn change(&self, zone: &str, changes: &[Change<'_>]) -> Result<(), DnsError> {
        let xml = self
            .call(
                Method::POST,
                &format!("/hostedzone/{zone}/rrset"),
                &[],
                Some(build_change_batch(changes)),
                "ChangeResourceRecordSets",
            )
            .await?;
        let info = parse_change_info(&xml).map_err(DnsError::Failed)?;
        if !self.config.wait_in_sync {
            return Ok(());
        }
        let deadline = Instant::now() + self.config.change_sync_timeout;
        loop {
            let xml = self
                .call(
                    Method::GET,
                    &format!("/change/{}", info.id),
                    &[],
                    None,
                    "GetChange",
                )
                .await?;
            let current = parse_change_info(&xml).map_err(DnsError::Failed)?;
            if current.status == "INSYNC" {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(DnsError::Timeout(format!(
                    "Route53 change {} still {} after {:?}",
                    info.id, current.status, self.config.change_sync_timeout
                )));
            }
            if !self.config.change_poll_interval.is_zero() {
                tokio::time::sleep(self.config.change_poll_interval).await;
            }
        }
    }
}
