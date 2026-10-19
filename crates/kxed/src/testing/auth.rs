use super::{TestApp, TestClient};
use crate::AppCtx;
use kxed_core::ExposeSecret;
use kxed_plugin_auth::{AuthGuards, AuthPrincipal, LoginOptions};

impl TestApp {
    /// 在默认 guard 上为 `principal` 签发一个真实 token，返回带着它的客户端；撤销、停用账户与过期照常让它失效。
    /// 账户 validator 拒绝、没有注册 `AuthPlugin`，或默认 guard 没有认证记录存储时 panic；`with_accounts()` 的账户表只认带安全戳的
    /// principal，先用 `create_account` 造账户。
    pub async fn acting_as(&self, principal: AuthPrincipal) -> TestClient {
        let guard = self.guards().default_guard().as_str().to_owned();
        self.acting_as_on(&guard, principal).await
    }

    /// 同 [`TestApp::acting_as`]，签发在 `guard` 上；请求路径由 `auth.guard_paths` 归到这个 guard 时才认这个 token。
    pub async fn acting_as_on(
        &self,
        guard: impl AsRef<str>,
        principal: AuthPrincipal,
    ) -> TestClient {
        let guard = guard.as_ref();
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
        self.client().with_token(issued.token.expose_secret())
    }

    /// 在 `AuthPlugin::new().with_accounts()` 的账户表里注册一个账户，返回带安全戳的 principal，可直接交给 [`TestApp::acting_as`]。
    /// 没有用 `with_accounts()`、用户名已被占用或密码不合规时 panic。
    #[cfg(any(
        feature = "auth-sqlite",
        feature = "auth-postgres",
        feature = "auth-mysql",
        feature = "seaorm-sqlite",
        feature = "seaorm-postgres",
        feature = "seaorm-mysql"
    ))]
    pub async fn create_account(&self, username: &str, password: &str) -> AuthPrincipal {
        use kxed_plugin_auth::AppCtxAuth;
        let ctx = AsRef::<AppCtx>::as_ref(&self.running);
        let accounts = ctx.accounts().unwrap_or_else(|error| {
            panic!("create_account needs AuthPlugin::new().with_accounts(): {error}")
        });
        accounts
            .register(username, password.to_owned().into())
            .await
            .unwrap_or_else(|error| panic!("create_account could not register {username}: {error}"))
    }

    fn guards(&self) -> std::sync::Arc<AuthGuards> {
        AsRef::<AppCtx>::as_ref(&self.running)
            .state::<AuthGuards>()
            .expect("acting_as needs AuthPlugin registered on the App")
    }
}
