use super::acme_dns::{group_dns01_challenges, Dns01Client, Dns01Config, DnsChallengeRecord};
use super::AcmeChallengeStore;
use instant_acme::{AuthorizationStatus, ChallengeType, Order, OrderStatus, RetryPolicy};

pub(super) async fn poll_order_ready(order: &mut Order) -> Result<OrderStatus, String> {
    order
        .poll_ready(&RetryPolicy::default())
        .await
        .map_err(|error| format!("ACME order poll_ready failed: {error}"))
}

pub(super) fn authz_needs_challenge(status: AuthorizationStatus) -> Result<bool, String> {
    match status {
        AuthorizationStatus::Valid => Ok(false),
        AuthorizationStatus::Pending => Ok(true),
        other => Err(format!("ACME authorization in unexpected state: {other:?}")),
    }
}

pub(super) struct ChallengeGuard {
    pub(super) store: AcmeChallengeStore,
    pub(super) tokens: Vec<String>,
}

impl ChallengeGuard {
    pub(super) fn register(&mut self, token: String, key_auth: String) {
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

pub(super) async fn complete_http01_authorizations(
    challenges: &AcmeChallengeStore,
    order: &mut Order,
) -> Result<OrderStatus, String> {
    let mut challenge_guard = ChallengeGuard {
        store: challenges.clone(),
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

pub(super) async fn complete_dns01_authorizations(
    dns_config: Option<Dns01Config>,
    order: &mut Order,
) -> Result<OrderStatus, String> {
    let dns_config =
        dns_config.ok_or_else(|| "server.tls.acme.dns is required for dns-01".to_owned())?;
    let dns_client = Dns01Client::new(dns_config)?;
    let mut presented = Vec::new();
    let outcome = drive_dns01_authorizations(order, &dns_client, &mut presented).await;
    if !presented.is_empty() {
        dns_client.cleanup_all(&presented).await;
    }
    outcome
}

async fn drive_dns01_authorizations(
    order: &mut Order,
    dns_client: &Dns01Client,
    presented: &mut Vec<DnsChallengeRecord>,
) -> Result<OrderStatus, String> {
    let mut pending = Vec::new();
    {
        let mut authorizations = order.authorizations();
        while let Some(result) = authorizations.next().await {
            let mut authz =
                result.map_err(|error| format!("ACME authorization fetch failed: {error}"))?;
            if !authz_needs_challenge(authz.status)? {
                continue;
            }
            let domain = authz.identifier().to_string();
            let challenge = authz
                .challenge(ChallengeType::Dns01)
                .ok_or_else(|| "ACME server did not offer a dns-01 challenge".to_owned())?;
            pending.push((domain, challenge.key_authorization().dns_value()));
        }
    }
    let groups = group_dns01_challenges(&pending);
    for group in &groups {
        presented.push(dns_client.present_group(group).await?);
    }
    if !groups.is_empty() {
        let wait = dns_client.propagation_wait();
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
    }
    {
        let mut authorizations = order.authorizations();
        while let Some(result) = authorizations.next().await {
            let mut authz =
                result.map_err(|error| format!("ACME authorization fetch failed: {error}"))?;
            if !authz_needs_challenge(authz.status)? {
                continue;
            }
            let mut challenge = authz
                .challenge(ChallengeType::Dns01)
                .ok_or_else(|| "ACME server did not offer a dns-01 challenge".to_owned())?;
            challenge
                .set_ready()
                .await
                .map_err(|error| format!("ACME DNS-01 challenge set_ready failed: {error}"))?;
        }
    }
    poll_order_ready(order).await
}
