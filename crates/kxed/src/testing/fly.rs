use super::{TestApp, TestClient};
use kxed_plugins::livecell::{FlyAccounts, StatelessSsoClaims};

impl TestApp {
    /// stateless SSO 子应用的 [`TestApp::acting_as`]：按 `claims`（用户、租户、岗位、有效期）封出与 Hub 同格式的 SSO Cookie，返回带着它的会话客户端。
    /// Cookie 照常验签、查吊销、同步岗位；启用了 `MeshPlugin`（`mesh.enabled = true`）时缺省吊销模式向 Hub 核对，没有 Hub 的测试要把 `fly.accounts.sso.revocation.mode` 设为 `off`。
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
