use super::{Shop, GUARD, PASSWORD};
use crate::seed::DAVE_TOTP_SECRET;
use kxed::config::SecretString;
use kxed::plugins::auth::{LoginOptions, LoginStep, TotpSecret, TOTP_STEP_SECONDS};
use kxed::plugins::livecell::sdui::Viewer;
use kxed::plugins::livecell::AppCtxLivecell;

impl Shop {
    /// 与登录后的页面一样带一个真实签发的会话；不是该租户成员时签发被拒，viewer 没有会话，procedure 调用按 401 拒绝。
    pub(super) async fn viewer(&self, username: &str, tenant: &str) -> Viewer {
        let viewer = Viewer::authenticated(self.id(username).await)
            .with_guard(GUARD)
            .with_tenant(tenant.to_owned());
        let accounts = self.ctx.fly_two_factor().unwrap();
        let login = accounts.login(username, SecretString::from(PASSWORD), Some(tenant));
        let principal = match login.await.unwrap() {
            LoginStep::Authenticated(principal) => principal,
            LoginStep::Challenge(challenge) => {
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
                let step = (now.unwrap().as_secs() as i64).div_euclid(TOTP_STEP_SECONDS);
                let secret = TotpSecret::from_bytes(DAVE_TOTP_SECRET).unwrap();
                let code = secret.code(step);
                accounts.verify(&challenge, &code).await.unwrap()
            }
        };
        match accounts
            .auth_sessions()
            .issue_token(principal, LoginOptions::default())
            .await
        {
            Ok(issued) => viewer.with_auth_session(issued.session.id),
            Err(_) => viewer,
        }
    }
}
