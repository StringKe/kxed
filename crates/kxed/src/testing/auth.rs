use super::{TestApp, TestClient};
use crate::AppCtx;
use kxed_core::ExposeSecret;
use kxed_plugin_auth::{AuthGuards, AuthPrincipal, LoginOptions};

impl TestApp {
    /// 在默认 guard 上为 `principal` 签发一个真实 token，返回带着它的客户端；撤销、停用账户与过期照常让它失效。
    /// 账户 validator 拒绝、没有注册 `AuthPlugin`，或默认 guard 没有认证记录存储时 panic。
    pub async fn acting_as(&self, principal: AuthPrincipal) -> TestClient {
        let guard = self.guards().default_guard().as_str().to_owned();
        self.acting_as_on(&guard, principal).await
    }

    /// 同 [`TestApp::acting_as`]，签发在 `guard` 上；请求路径由 `auth.guard_paths` 归到这个 guard 时才认这个 token。
    pub async fn acting_as_on(&self, guard: &str, principal: AuthPrincipal) -> TestClient {
        let guards = self.guards();
        let sessions = guards.get(guard).unwrap_or_else(|| {
            panic!("guard {guard} has no auth record store; give it with_store or with_database")
        });
        let options = LoginOptions {
            device: "kxed-testing".to_owned(),
            ..LoginOptions::default()
        };
        let subject = principal.subject.clone();
        let issued = sessions
            .issue_token(principal, options)
            .await
            .unwrap_or_else(|error| {
                panic!("acting_as could not sign in {subject} on guard {guard}: {error}")
            });
        self.with_token(issued.token.expose_secret())
    }

    fn guards(&self) -> std::sync::Arc<AuthGuards> {
        AsRef::<AppCtx>::as_ref(&self.running)
            .state::<AuthGuards>()
            .expect("acting_as needs AuthPlugin registered on the App")
    }
}
