use super::route53_http::ROUTE53_API_PREFIX;
use super::route53_xml::{
    build_change_txt_xml, ensure_trailing_dot, parse_change_info, parse_hosted_zones,
    parse_resource_record_sets, strip_id_prefix, unquote_txt_value,
};
use super::sigv4::AwsCredentials;
use super::{candidate_zones, normalize_domain, Dns01Client};
use std::collections::BTreeSet;

const ROUTE53_TXT_TTL: u32 = 60;
const MAX_CNAME_HOPS: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in super::super) struct Route53RecordRef {
    pub(super) zone_id: String,
    pub(super) target_fqdn: String,
    pub(super) ttl: u32,
}

impl Dns01Client {
    pub(super) async fn r53_present_group(
        &self,
        fqdn: &str,
        values: &[String],
    ) -> Result<Route53RecordRef, String> {
        let creds = self.r53_creds()?;
        let (zone_id, target_fqdn) = self.r53_resolve_target(&creds, fqdn).await?;
        let existing = self
            .r53_get_txt_rrset(&creds, &zone_id, &target_fqdn)
            .await?;
        let ttl = existing
            .as_ref()
            .and_then(|r| r.ttl)
            .unwrap_or(ROUTE53_TXT_TTL);
        let mut merged = existing.map(|r| r.values).unwrap_or_default();
        for value in values {
            if !merged.contains(value) {
                merged.push(value.clone());
            }
        }
        let change_id = self
            .r53_change_txt(&creds, &zone_id, "UPSERT", &target_fqdn, ttl, &merged)
            .await?;
        self.r53_wait_insync(&creds, &change_id).await?;
        Ok(Route53RecordRef {
            zone_id,
            target_fqdn,
            ttl,
        })
    }

    pub(super) async fn r53_cleanup_group(
        &self,
        record: &Route53RecordRef,
        presented_values: &[String],
    ) -> Result<(), String> {
        let creds = self.r53_creds()?;
        let Some(existing) = self
            .r53_get_txt_rrset(&creds, &record.zone_id, &record.target_fqdn)
            .await?
        else {
            return Ok(());
        };
        let ttl = existing.ttl.unwrap_or(record.ttl);
        let remaining: Vec<String> = existing
            .values
            .iter()
            .filter(|v| !presented_values.contains(v))
            .cloned()
            .collect();
        let change_id = if remaining.is_empty() {
            self.r53_change_txt(
                &creds,
                &record.zone_id,
                "DELETE",
                &record.target_fqdn,
                ttl,
                &existing.values,
            )
            .await?
        } else if remaining.len() == existing.values.len() {
            return Ok(());
        } else {
            self.r53_change_txt(
                &creds,
                &record.zone_id,
                "UPSERT",
                &record.target_fqdn,
                ttl,
                &remaining,
            )
            .await?
        };
        self.r53_wait_insync(&creds, &change_id).await
    }

    async fn r53_resolve_target(
        &self,
        creds: &AwsCredentials,
        initial_fqdn: &str,
    ) -> Result<(String, String), String> {
        let mut current = normalize_domain(initial_fqdn);
        let mut visited = BTreeSet::new();
        visited.insert(current.clone());
        for hop in 0..=MAX_CNAME_HOPS {
            let zone_id = self.r53_resolve_zone(creds, &current, hop == 0).await?;
            let Some(cname_target) = self.r53_lookup_cname(creds, &zone_id, &current).await? else {
                return Ok((zone_id, current));
            };
            if hop == MAX_CNAME_HOPS {
                return Err(format!(
                    "Route53 CNAME delegation for {initial_fqdn} exceeded {MAX_CNAME_HOPS} hops"
                ));
            }
            if !visited.insert(cname_target.clone()) {
                return Err(format!(
                    "Route53 CNAME delegation loop detected at {cname_target}"
                ));
            }
            current = cname_target;
        }
        Err(format!(
            "Route53 CNAME delegation resolution failed for {initial_fqdn}"
        ))
    }

    async fn r53_resolve_zone(
        &self,
        creds: &AwsCredentials,
        fqdn: &str,
        prefer_configured: bool,
    ) -> Result<String, String> {
        if prefer_configured {
            if let Some(ref configured) = self.config.zone_id {
                return Ok(strip_id_prefix(configured, "/hostedzone/"));
            }
        }
        for candidate in candidate_zones(fqdn) {
            let path = format!("{ROUTE53_API_PREFIX}/hostedzonesbyname");
            let xml = self
                .r53_request(
                    creds,
                    reqwest::Method::GET,
                    &path,
                    &[("dnsname", &candidate), ("maxitems", "100")],
                    b"",
                    "ListHostedZonesByName",
                )
                .await?;
            let zones = parse_hosted_zones(&xml);
            let matched = zones
                .iter()
                .filter(|z| !z.private_zone && domain_matches_zone(fqdn, &z.name))
                .max_by_key(|z| z.name.len())
                .or_else(|| {
                    zones
                        .iter()
                        .filter(|z| domain_matches_zone(fqdn, &z.name))
                        .max_by_key(|z| z.name.len())
                });
            if let Some(zone) = matched {
                return Ok(zone.id.clone());
            }
        }
        if let Some(ref configured) = self.config.zone_id {
            return Ok(strip_id_prefix(configured, "/hostedzone/"));
        }
        Err(format!("Route53 hosted zone not found for {fqdn}"))
    }

    async fn r53_lookup_cname(
        &self,
        creds: &AwsCredentials,
        zone_id: &str,
        fqdn: &str,
    ) -> Result<Option<String>, String> {
        let path = format!("{ROUTE53_API_PREFIX}/hostedzone/{zone_id}/rrset");
        let fqdn_dot = ensure_trailing_dot(fqdn);
        let xml = self
            .r53_request(
                creds,
                reqwest::Method::GET,
                &path,
                &[("maxitems", "10"), ("name", &fqdn_dot), ("type", "CNAME")],
                b"",
                "ListResourceRecordSets(CNAME)",
            )
            .await?;
        let target = parse_resource_record_sets(&xml)
            .into_iter()
            .find(|r| r.name == fqdn && r.record_type == "CNAME")
            .and_then(|r| r.values.into_iter().next())
            .map(|v| normalize_domain(&v))
            .filter(|v| !v.is_empty());
        Ok(target)
    }

    async fn r53_get_txt_rrset(
        &self,
        creds: &AwsCredentials,
        zone_id: &str,
        fqdn: &str,
    ) -> Result<Option<ExistingTxt>, String> {
        let path = format!("{ROUTE53_API_PREFIX}/hostedzone/{zone_id}/rrset");
        let fqdn_dot = ensure_trailing_dot(fqdn);
        let xml = self
            .r53_request(
                creds,
                reqwest::Method::GET,
                &path,
                &[("maxitems", "10"), ("name", &fqdn_dot), ("type", "TXT")],
                b"",
                "ListResourceRecordSets(TXT)",
            )
            .await?;
        let existing = parse_resource_record_sets(&xml)
            .into_iter()
            .find(|r| r.name == fqdn && r.record_type == "TXT")
            .map(|r| ExistingTxt {
                ttl: r.ttl,
                values: r.values.iter().map(|v| unquote_txt_value(v)).collect(),
            });
        Ok(existing)
    }

    async fn r53_change_txt(
        &self,
        creds: &AwsCredentials,
        zone_id: &str,
        action: &str,
        fqdn: &str,
        ttl: u32,
        values: &[String],
    ) -> Result<String, String> {
        let path = format!("{ROUTE53_API_PREFIX}/hostedzone/{zone_id}/rrset");
        let body = build_change_txt_xml(action, fqdn, ttl, values);
        let xml = self
            .r53_request(
                creds,
                reqwest::Method::POST,
                &path,
                &[],
                body.as_bytes(),
                "ChangeResourceRecordSets",
            )
            .await?;
        let info = parse_change_info(&xml)?;
        Ok(info.id)
    }
}

struct ExistingTxt {
    ttl: Option<u32>,
    values: Vec<String>,
}

fn domain_matches_zone(fqdn: &str, zone: &str) -> bool {
    fqdn == zone
        || fqdn
            .strip_suffix(zone)
            .is_some_and(|prefix| prefix.ends_with('.'))
}
