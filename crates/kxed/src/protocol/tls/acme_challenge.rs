use super::AcmeChallengeStore;
use instant_acme::{AuthorizationStatus, Order, OrderStatus, RetryPolicy};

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
