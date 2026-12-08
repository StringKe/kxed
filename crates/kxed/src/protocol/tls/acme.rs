use super::acme_cache::{
    atomic_write, now_unix, resolve_directory_url, CachedCert, ACCOUNT_FILE, CERT_FILE, KEY_FILE,
};
use super::record_not_after;
use super::redirect::AcmeChallengeStore;
use super::reload::parse_certified_key;
use super::sni::SniReloadingResolver;
use crate::plugin::{PluginResult, PluginStopToken};
use instant_acme::{
    Account, AccountCredentials, AuthorizationStatus, ChallengeType, Identifier, NewAccount,
    NewOrder, OrderStatus, RetryPolicy,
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

#[derive(Clone, Debug)]
pub(super) struct AcmeConfig {
    pub(super) domains: Vec<String>,
    pub(super) email: Option<String>,
    pub(super) directory: String,
    pub(super) cache_dir: PathBuf,
    pub(super) renew_before: Duration,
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
        std::fs::create_dir_all(&self.config.cache_dir).map_err(|error| {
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

        let mut challenge_guard = ChallengeGuard::new(self.challenges.clone());
        let mut authorizations = order.authorizations();
        while let Some(result) = authorizations.next().await {
            let mut authz =
                result.map_err(|error| format!("ACME authorization fetch failed: {error}"))?;
            match authz.status {
                AuthorizationStatus::Valid => continue,
                AuthorizationStatus::Pending => {}
                status => {
                    return Err(format!(
                        "ACME authorization in unexpected state: {status:?}"
                    ))
                }
            }
            let mut challenge = authz
                .challenge(ChallengeType::Http01)
                .ok_or_else(|| "ACME server did not offer an http-01 challenge".to_owned())?;
            let token = challenge.token.clone();
            let key_auth = challenge.key_authorization().as_str().to_owned();
            challenge_guard.register(token, key_auth);
            challenge
                .set_ready()
                .await
                .map_err(|error| format!("ACME challenge set_ready failed: {error}"))?;
        }
        let status = order
            .poll_ready(&RetryPolicy::default())
            .await
            .map_err(|error| format!("ACME order poll_ready failed: {error}"))?;
        drop(challenge_guard);
        if status != OrderStatus::Ready {
            return Err(format!("ACME order did not become ready: {status:?}"));
        }

        let key_pair =
            KeyPair::generate().map_err(|error| format!("ACME key generation failed: {error}"))?;
        let params = CertificateParams::new(self.config.domains.clone())
            .map_err(|error| format!("ACME CSR params failed: {error}"))?;
        let csr = params
            .serialize_request(&key_pair)
            .map_err(|error| format!("ACME CSR serialization failed: {error}"))?;
        order
            .finalize_csr(csr.der())
            .await
            .map_err(|error| format!("ACME finalize_csr failed: {error}"))?;
        let cert_chain_pem = order
            .poll_certificate(&RetryPolicy::default())
            .await
            .map_err(|error| format!("ACME poll_certificate failed: {error}"))?;
        let key_pem = key_pair.serialize_pem();
        let (certified, not_after) = parse_certified_key(
            cert_chain_pem.as_bytes(),
            key_pem.as_bytes(),
            "acme issued certificate",
            "acme generated key",
            &self.provider,
        )?;
        atomic_write(
            &self.config.cache_dir.join(KEY_FILE),
            key_pem.as_bytes(),
            true,
        )?;
        atomic_write(
            &self.config.cache_dir.join(CERT_FILE),
            cert_chain_pem.as_bytes(),
            false,
        )?;
        Ok((certified, not_after))
    }

    async fn load_or_create_account(&self) -> Result<Account, String> {
        let account_path = self.config.cache_dir.join(ACCOUNT_FILE);
        if let Ok(bytes) = std::fs::read(&account_path) {
            if let Ok(credentials) = serde_json::from_slice::<AccountCredentials>(&bytes) {
                let builder = Account::builder()
                    .map_err(|error| format!("ACME account builder failed: {error}"))?;
                return builder
                    .from_credentials(credentials)
                    .await
                    .map_err(|error| format!("ACME account restore failed: {error}"));
            }
        }
        let contact_string = self
            .config
            .email
            .as_deref()
            .map(|email| format!("mailto:{email}"));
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
        atomic_write(&account_path, &serialized, true)?;
        Ok(account)
    }
}

struct ChallengeGuard {
    store: AcmeChallengeStore,
    tokens: Vec<String>,
}

impl ChallengeGuard {
    fn new(store: AcmeChallengeStore) -> Self {
        Self {
            store,
            tokens: Vec::new(),
        }
    }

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
