use super::{Dns01Client, Dns01Config, DnsChallengeGroup, DnsProvider, ProviderRecord};
use kxed_plugins::dns::{
    CloudflareConfig, DnsConflictPolicy, DnsOwner, DnsRecordClient, DnsRecordData, DnsRecordKey,
    DnsRecordSpec, DnsRecordType, DnsTtl,
};

const ACME_OWNER: &str = "kxed-acme";
const CLOUDFLARE_TXT_TTL: u32 = 120;
#[cfg(feature = "tls-acme-route53")]
const ROUTE53_TXT_TTL: u32 = 60;
#[cfg(feature = "tls-acme-route53")]
const MAX_CNAME_HOPS: usize = 8;

pub(super) fn build_record_client(config: &Dns01Config) -> Result<Option<DnsRecordClient>, String> {
    let client = match config.provider {
        DnsProvider::Webhook => return Ok(None),
        DnsProvider::Cloudflare => {
            let token = config
                .api_token
                .as_deref()
                .filter(|t| !t.is_empty())
                .ok_or("ACME DNS-01 Cloudflare api_token is missing")?;
            let mut cf = CloudflareConfig::new(token);
            if let Some(zone_id) = &config.zone_id {
                cf = cf.with_zone_id(zone_id.clone());
            }
            if let Some(base_url) = &config.api_base_url {
                cf = cf.with_api_base_url(base_url.clone());
            }
            DnsRecordClient::cloudflare(cf)
        }
        #[cfg(feature = "tls-acme-route53")]
        DnsProvider::Route53 => DnsRecordClient::route53(route53_config(config)?),
    };
    client.map(Some).map_err(|error| error.to_string())
}

#[cfg(feature = "tls-acme-route53")]
fn route53_config(config: &Dns01Config) -> Result<kxed_plugins::dns::Route53Config, String> {
    let read = |value: &Option<String>, env: &str| {
        value
            .clone()
            .or_else(|| std::env::var(env).ok())
            .filter(|s| !s.trim().is_empty())
    };
    let key_id = read(&config.aws_access_key_id, "AWS_ACCESS_KEY_ID").ok_or(
        "ACME DNS-01 Route53 credentials missing: set aws_access_key_id or AWS_ACCESS_KEY_ID",
    )?;
    let secret = read(&config.aws_secret_access_key, "AWS_SECRET_ACCESS_KEY").ok_or(
        "ACME DNS-01 Route53 credentials missing: set aws_secret_access_key or AWS_SECRET_ACCESS_KEY",
    )?;
    let mut credentials = kxed_plugins::aws_sigv4::AwsCredentials::new(key_id, secret);
    if let Some(token) = read(&config.aws_session_token, "AWS_SESSION_TOKEN") {
        credentials = credentials.with_session_token(token);
    }
    let mut route53 = kxed_plugins::dns::Route53Config::new(credentials);
    if let Some(region) = config.aws_region.as_deref().filter(|r| !r.is_empty()) {
        route53 = route53.with_region(region);
    }
    if let Some(zone_id) = &config.zone_id {
        route53 = route53.with_hosted_zone_id(zone_id.clone());
    }
    if let Some(base_url) = &config.api_base_url {
        route53 = route53.with_api_base_url(base_url.clone());
    }
    if let Some(interval) = config.change_poll_interval {
        route53 = route53.with_change_poll_interval(interval);
    }
    Ok(route53)
}

fn owner() -> Result<DnsOwner, String> {
    DnsOwner::new(ACME_OWNER).map_err(|error| error.to_string())
}

fn txt_spec(
    name: &str,
    zone: Option<&str>,
    values: &[String],
    ttl: u32,
) -> Result<DnsRecordSpec, String> {
    let mut spec = DnsRecordSpec::new(name, DnsRecordData::Txt(values.to_vec()), owner()?)
        .with_ttl(DnsTtl::Seconds(ttl))
        .with_conflict(DnsConflictPolicy::Coexist);
    if let Some(zone) = zone {
        spec = spec.in_zone(zone);
    }
    Ok(spec)
}

impl Dns01Client {
    fn record_client(&self) -> Result<&DnsRecordClient, String> {
        self.records
            .as_ref()
            .ok_or_else(|| "ACME DNS-01 provider has no record client".to_owned())
    }

    pub(super) async fn records_present_cloudflare(
        &self,
        group: &DnsChallengeGroup,
    ) -> Result<ProviderRecord, String> {
        let spec = txt_spec(&group.fqdn, None, &group.values, CLOUDFLARE_TXT_TTL)?;
        self.record_client()?
            .upsert(&spec)
            .await
            .map_err(|error| error.to_string())?;
        Ok(ProviderRecord {
            name: group.fqdn.clone(),
            zone: None,
        })
    }

    #[cfg(feature = "tls-acme-route53")]
    pub(super) async fn records_present_route53(
        &self,
        group: &DnsChallengeGroup,
    ) -> Result<ProviderRecord, String> {
        let (name, zone) = self.route53_delegation_target(&group.fqdn).await?;
        let spec = txt_spec(&name, zone.as_deref(), &group.values, ROUTE53_TXT_TTL)?;
        self.record_client()?
            .upsert(&spec)
            .await
            .map_err(|error| error.to_string())?;
        Ok(ProviderRecord { name, zone })
    }

    #[cfg(feature = "tls-acme-route53")]
    async fn route53_delegation_target(
        &self,
        initial: &str,
    ) -> Result<(String, Option<String>), String> {
        let client = self.record_client()?;
        let configured = self.config.zone_id.clone();
        let mut current = super::normalize_domain(initial);
        let mut visited = std::collections::BTreeSet::from([current.clone()]);
        for hop in 0..=MAX_CNAME_HOPS {
            let zone = if hop == 0 {
                configured.as_deref()
            } else {
                None
            };
            let Some(target) = client
                .find_cname(&current, zone)
                .await
                .map_err(|error| error.to_string())?
            else {
                return Ok((current, if hop == 0 { configured } else { None }));
            };
            if hop == MAX_CNAME_HOPS {
                return Err(format!(
                    "Route53 CNAME delegation for {initial} exceeded {MAX_CNAME_HOPS} hops"
                ));
            }
            if !visited.insert(target.clone()) {
                return Err(format!(
                    "Route53 CNAME delegation loop detected at {target}"
                ));
            }
            current = target;
        }
        Err(format!(
            "Route53 CNAME delegation resolution failed for {initial}"
        ))
    }

    pub(super) async fn records_cleanup(
        &self,
        target: &ProviderRecord,
        values: &[String],
    ) -> Result<(), String> {
        let mut key =
            DnsRecordKey::new(&target.name, DnsRecordType::Txt).only_values(values.to_vec());
        if let Some(zone) = &target.zone {
            key = key.in_zone(zone);
        }
        self.record_client()?
            .delete(&key, &owner()?)
            .await
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
}
