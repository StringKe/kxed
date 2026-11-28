//! 自助注册的 JSON 接口，与 `/account/register` 页面走同一个入口 `FlyAccounts::register`：按来源占登录同一份额度，只开户不加入任何租户，成功后这个 session 已登录。
//! 匿名访客加进已有租户等于公开这个租户的数据，新账户由租户管理员经 `invite` 接口加入；路径登记在 `config/auth.toml` 的 `anonymous_paths`。

use kxed::plugins::session::Session;
use kxed::prelude::*;

pub const ROUTE: &str = "/api/signup";

#[derive(Deserialize)]
pub struct Signup {
    pub username: String,
    pub password: String,
}

/// 成功 201 返回账户 id；用户名被占用 409 `username_taken`，密码太短 422 `password_too_short`，超限 429 `rate_limited`。
pub async fn signup(
    ctx: AppCtx,
    session: Session,
    Json(signup): Json<Signup>,
) -> Result<(StatusCode, String), AppErr> {
    let accounts = ctx.fly_accounts()?;
    let source = ctx.client_ip();
    let id = accounts
        .register(&session, source, &signup.username, &signup.password)
        .await?;
    Ok((StatusCode::CREATED, id.to_string()))
}
