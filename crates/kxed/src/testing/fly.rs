use super::{TestApp, TestClient};
use kxed_plugins::livecell::{FlyAccounts, StatelessSsoClaims};

impl TestApp {
    /// 无状态 SSO 子应用的 [`TestApp::acting_as`]。按 `claims` 中的用户、租户、成员角色和有效期签发总台格式的 Cookie。
    /// 子站照常验签和核对吊销。启用 `MeshPlugin` 但没有 Hub 的测试需设 `fly.accounts.sso.revocation.mode = "off"`。
    /// 没有注册 Fly 账户插件、应用不是 stateless SSO，或票据超过浏览器 Cookie 上限时 panic。
    pub fn acting_as_sso(&self, claims: &StatelessSsoClaims) -> TestClient {
        let accounts = self
            .running
            .app()
            .state::<FlyAccounts>()
            .expect("acting_as_sso needs a Fly account plugin registered on the App");
        let cookie = accounts
            .stateless_sso_cookie(claims)
            .unwrap_or_else(|error| panic!("acting_as_sso could not seal the SSO cookie: {error}"));
        self.session_client_with(Some(&cookie))
    }
}
