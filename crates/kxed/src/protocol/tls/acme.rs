use super::acme_cache::{
    atomic_write, now_unix, resolve_directory_url, CachedCert, ACCOUNT_FILE, CERT_FILE, KEY_FILE,
};
use super::acme_dns::{Dns01Client, Dns01Config, DnsChallengeRecord};
use super::record_not_after;
use super::redirect::AcmeChallengeStore;
use super::reload::parse_certified_key;
use super::sni::SniReloadingResolver;
use crate::plugin::{PluginResult, PluginStopToken};
use instant_acme::{
    Account, AccountCredentials, AuthorizationStatus, ChallengeType, Identifier, NewAccount,
    NewOrder, Order, OrderStatus, RetryPolicy,
};
use rcgen::{CertificateParams, KeyPair};
use rustls::crypto::CryptoProvider;
use rustls::sign::CertifiedKey;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

const MAX_CHECK_INTERVAL: Duration = Duration::from_secs(12 * 60 * 60);
const INITIAL_RETRY_BACKOFF: Duration = Duration::from_secs(30);
const MAX_RETRY_BACKOFF: Duration = Duration::from_secs(60 * 60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AcmeChallengeMode {
    Http01,
    Dns01,
}

#[derive(Clone, Debug)]
pub(super) struct AcmeConfig {
    pub(super) domains: Vec<String>,
    pub(super) email: Option<String>,
    pub(super) directory: String,
    pub(super) cache_dir: PathBuf,
    pub(super) renew_before: Duration,
    pub(super) challenge: AcmeChallengeMode,
    pub(super) dns: Option<Dns01Config>,
}

pub(super) struct AcmeRunner {
    config: AcmeConfig,
    provider: Arc<CryptoProvider>,
    resolver: Arc<SniReloadingResolver>,
    challenges: AcmeChallengeStore,
    current_not_after: Option<i64>,
    force_initial_renew: bool,
}

impl AcmeRunner {
    pub(super) fn new(
        config: AcmeConfig,
        provider: Arc<CryptoProvider>,
        resolver: Arc<SniReloadingResolver>,
        challenges: AcmeChallengeStore,
        cached: Option<&CachedCert>,
    ) -> Self {
        Self {
            config,
            provider,
            resolver,
            challenges,
            current_not_after: cached.map(|c| c.not_after),
            force_initial_renew: cached.is_none_or(|c| c.needs_renewal),
        }
    }

    pub(super) async fn run(mut self, stop: PluginStopToken) -> PluginResult {
        let mut backoff = INITIAL_RETRY_BACKOFF;
        loop {
            if self.should_renew_now() {
                match self.provision().await {
                    Ok((key, not_after)) => {
                        self.resolver
                            .update_acme(self.config.domains.clone(), Arc::new(key));
                        record_not_after(not_after);
                        self.current_not_after = Some(not_after);
                        self.force_initial_renew = false;
                        backoff = INITIAL_RETRY_BACKOFF;
                        tracing::info!(
                            target: "kxed::runtime",
                            category = "tls",
                            domains = ?self.config.domains,
                            not_after,
                            "ACME certificate provisioned and loaded"
                        );
                    }
                    Err(error) => {
                        tracing::warn!(
                            target: "kxed::runtime",
                            category = "tls",
                            error = %error,
                            retry_in_secs = backoff.as_secs(),
                            "ACME certificate provisioning failed; will retry"
                        );
                        tokio::select! {
                            biased;
                            () = stop.cancelled() => return Ok(()),
                            () = tokio::time::sleep(backoff) => {}
                        }
                        backoff = (backoff * 2).min(MAX_RETRY_BACKOFF);
                        continue;
                    }
                }
            }
            let wait = self.next_sleep_duration();
            tokio::select! {
                biased;
                () = stop.cancelled() => return Ok(()),
                () = tokio::time::sleep(wait) => {}
            }
        }
    }

    fn should_renew_now(&self) -> bool {
        if self.force_initial_renew {
            return true;
        }
        let Some(not_after) = self.current_not_after else {
            return true;
        };
        let renew_secs = i64::try_from(self.config.renew_before.as_secs()).unwrap_or(i64::MAX);
        now_unix().saturating_add(renew_secs) >= not_after
    }

    fn next_sleep_duration(&self) -> Duration {
        let Some(not_after) = self.current_not_after else {
            return INITIAL_RETRY_BACKOFF;
        };
        let renew_secs = i64::try_from(self.config.renew_before.as_secs()).unwrap_or(i64::MAX);
        let renew_at = not_after.saturating_sub(renew_secs);
        let remaining = renew_at.saturating_sub(now_unix()).max(1) as u64;
        Duration::from_secs(remaining).min(MAX_CHECK_INTERVAL)
    }

    async fn provision(&self) -> Result<(CertifiedKey, i64), String> {
        tokio::fs::create_dir_all(&self.config.cache_dir)
            .await
            .map_err(|error| {
                format!(
                    "cannot create server.tls.acme.cache_dir {}: {error}",
                    self.config.cache_dir.display()
                )
            })?;
        let account = self.load_or_create_account().await?;
        let identifiers: Vec<Identifier> = self
            .config
            .domains
            .iter()
            .cloned()
            .map(Identifier::Dns)
            .collect();
        let mut order = account
            .new_order(&NewOrder::new(&identifiers))
            .await
            .map_err(|error| format!("ACME new_order failed: {error}"))?;

        let status = match self.config.challenge {
            AcmeChallengeMode::Http01 => self.complete_http01_authorizations(&mut order).await?,
            AcmeChallengeMode::Dns01 => self.complete_dns01_authorizations(&mut order).await?,
        };
        if status != OrderStatus::Ready {
            return Err(format!("ACME order did not become ready: {status:?}"));
        }

        let domains = self.config.domains.clone();
        let (key_pem, csr_der) = tokio::task::spawn_blocking(move || -> Result<_, String> {
            let key_pair = KeyPair::generate()
                .map_err(|error| format!("ACME key generation failed: {error}"))?;
            let csr = CertificateParams::new(domains)
                .map_err(|error| format!("ACME CSR params failed: {error}"))?
                .serialize_request(&key_pair)
                .map_err(|error| format!("ACME CSR serialization failed: {error}"))?;
            Ok((key_pair.serialize_pem(), csr.der().to_vec()))
        })
        .await
        .map_err(|error| format!("ACME key generation task failed: {error}"))??;

        order
            .finalize_csr(&csr_der)
            .await
            .map_err(|error| format!("ACME finalize_csr failed: {error}"))?;
        let cert_chain_pem = order
            .poll_certificate(&RetryPolicy::default())
            .await
            .map_err(|error| format!("ACME poll_certificate failed: {error}"))?;
        let (certified, not_after) = parse_certified_key(
            cert_chain_pem.as_bytes(),
            key_pem.as_bytes(),
            "acme issued certificate",
            "acme generated key",
            &self.provider,
        )?;
        let key_path = self.config.cache_dir.join(KEY_FILE);
        let cert_path = self.config.cache_dir.join(CERT_FILE);
        tokio::task::spawn_blocking(move || -> Result<(), String> {
            atomic_write(&key_path, key_pem.as_bytes(), true)?;
            atomic_write(&cert_path, cert_chain_pem.as_bytes(), false)?;
            Ok(())
        })
        .await
        .map_err(|error| format!("ACME certificate cache write task failed: {error}"))??;
        Ok((certified, not_after))
    }

    async fn load_or_create_account(&self) -> Result<Account, String> {
        let account_path = self.config.cache_dir.join(ACCOUNT_FILE);
        if let Ok(bytes) = tokio::fs::read(&account_path).await {
            if let Ok(credentials) = serde_json::from_slice::<AccountCredentials>(&bytes) {
                let builder = Account::builder()
                    .map_err(|error| format!("ACME account builder failed: {error}"))?;
                return builder
                    .from_credentials(credentials)
                    .await
                    .map_err(|error| format!("ACME account restore failed: {error}"));
            }
        }
        let contact_string = self.config.email.as_deref().map(|e| format!("mailto:{e}"));
        let contacts: Vec<&str> = contact_string.iter().map(String::as_str).collect();
        let directory_url = resolve_directory_url(&self.config.directory).to_owned();
        let builder =
            Account::builder().map_err(|error| format!("ACME account builder failed: {error}"))?;
        let (account, credentials) = builder
            .create(
                &NewAccount {
                    contact: &contacts,
                    terms_of_service_agreed: true,
                    only_return_existing: false,
                },
                directory_url,
                None,
            )
            .await
            .map_err(|error| format!("ACME account registration failed: {error}"))?;
        let serialized = serde_json::to_vec_pretty(&credentials)
            .map_err(|error| format!("ACME account serialization failed: {error}"))?;
        tokio::task::spawn_blocking(move || atomic_write(&account_path, &serialized, true))
            .await
            .map_err(|error| format!("ACME account cache write task failed: {error}"))??;
        Ok(account)
    }

    async fn complete_http01_authorizations(
        &self,
        order: &mut Order,
    ) -> Result<OrderStatus, String> {
        let mut challenge_guard = ChallengeGuard {
            store: self.challenges.clone(),
            tokens: Vec::new(),
        };
        let mut authorizations = order.authorizations();
        while let Some(result) = authorizations.next().await {
            let mut authz =
                result.map_err(|error| format!("ACME authorization fetch failed: {error}"))?;
            if !authz_needs_challenge(authz.status)? {
                continue;
            }
            let mut challenge = authz
                .challenge(ChallengeType::Http01)
                .ok_or_else(|| "ACME server did not offer an http-01 challenge".to_owned())?;
            challenge_guard.register(
                challenge.token.clone(),
                challenge.key_authorization().as_str().to_owned(),
            );
            challenge
                .set_ready()
                .await
                .map_err(|error| format!("ACME challenge set_ready failed: {error}"))?;
        }
        poll_order_ready(order).await
    }

    async fn complete_dns01_authorizations(
        &self,
        order: &mut Order,
    ) -> Result<OrderStatus, String> {
        let dns_config = self
            .config
            .dns
            .clone()
            .ok_or_else(|| "server.tls.acme.dns is required for dns-01".to_owned())?;
        let dns_client = Dns01Client::new(dns_config)?;
        let mut presented = Vec::new();
        let outcome = drive_dns01_authorizations(order, &dns_client, &mut presented).await;
        if !presented.is_empty() {
            dns_client.cleanup_all(&presented).await;
        }
        outcome
    }
}

async fn drive_dns01_authorizations(
    order: &mut Order,
    dns_client: &Dns01Client,
    presented: &mut Vec<DnsChallengeRecord>,
) -> Result<OrderStatus, String> {
    let mut authorizations = order.authorizations();
    while let Some(result) = authorizations.next().await {
        let mut authz =
            result.map_err(|error| format!("ACME authorization fetch failed: {error}"))?;
        if !authz_needs_challenge(authz.status)? {
            continue;
        }
        let domain = authz.identifier().to_string();
        let mut challenge = authz
            .challenge(ChallengeType::Dns01)
            .ok_or_else(|| "ACME server did not offer a dns-01 challenge".to_owned())?;
        let value = challenge.key_authorization().dns_value();
        presented.push(dns_client.present(&domain, &value).await?);
        let wait = dns_client.propagation_wait();
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
        challenge
            .set_ready()
            .await
            .map_err(|error| format!("ACME DNS-01 challenge set_ready failed: {error}"))?;
    }
    poll_order_ready(order).await
}

async fn poll_order_ready(order: &mut Order) -> Result<OrderStatus, String> {
    order
        .poll_ready(&RetryPolicy::default())
        .await
        .map_err(|error| format!("ACME order poll_ready failed: {error}"))
}

fn authz_needs_challenge(status: AuthorizationStatus) -> Result<bool, String> {
    match status {
        AuthorizationStatus::Valid => Ok(false),
        AuthorizationStatus::Pending => Ok(true),
        other => Err(format!("ACME authorization in unexpected state: {other:?}")),
    }
}

struct ChallengeGuard {
    store: AcmeChallengeStore,
    tokens: Vec<String>,
}

impl ChallengeGuard {
    fn register(&mut self, token: String, key_auth: String) {
        self.store.insert(token.clone(), key_auth);
        self.tokens.push(token);
    }
}

impl Drop for ChallengeGuard {
    fn drop(&mut self) {
        for token in &self.tokens {
            self.store.remove(token);
        }
    }
}
