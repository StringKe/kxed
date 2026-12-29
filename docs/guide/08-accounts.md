# 账户注册与登录接口

注册一个账号，检查重名与弱密码，再验证登录、读取身份和登出。示例只在本机内存存放最多 32 个账号，重启即清空。

## 配置身份检查和限流

新建 `Cargo.toml`。

```toml
[package]
name = "guide-accounts"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.101.0"

[dependencies]
kxed = { version = "0.0.19-alpha", features = ["auth", "security"] }
```

新建 `config/auth.toml`，保护 `/me` 和 `/logout`。

```toml
default_policy = "anonymous"
required_paths = ["/me", "/logout"]
```

新建 `config/security.toml`，分别限制登录和注册频率。

```toml
[[rate_limit.routes]]
path_prefix = "/login"
requests_per_minute = 5
burst = 5

[[rate_limit.routes]]
path_prefix = "/register"
requests_per_minute = 5
burst = 5
```

## 编写账户接口与入口

新建 `src/main.rs`。用户名统一转成小写。先计算密码哈希，再持有写锁检查重名并插入，避免并发注册同名账号。

```rust
use kxed::config::SecretString;
use kxed::plugins::auth::{
    AuthError, AuthPlugin, AuthPrincipal, AuthSessionValidator, LoginOptions,
    MemoryAuthStore, StoredAuthSession,
};
use kxed::prelude::*;
use std::collections::HashMap;
use std::sync::LazyLock;
use tokio::sync::RwLock;

struct User {
    id: String,
    hash: String,
}

static USERS: LazyLock<RwLock<HashMap<String, User>>> = LazyLock::new(RwLock::default);

struct Accounts;

impl AuthSessionValidator for Accounts {
    async fn is_valid(&self, session: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(USERS.read().await.values().any(|user| user.id == session.principal.subject))
    }
}

#[derive(Deserialize)]
struct Credentials {
    username: String,
    password: SecretString,
}

async fn register(ctx: AppCtx, Json(input): Json<Credentials>) -> Result<StatusCode, AppErr> {
    let name = input.username.trim().to_ascii_lowercase();
    if !(1..=32).contains(&name.len()) || !name.bytes().all(|c| c.is_ascii_alphanumeric()) {
        return Err(AppErr::unprocessable("invalid username"));
    }
    if input.password.expose_secret().chars().count() < 12 {
        return Err(AppErr::unprocessable("password too short"));
    }
    let hash = ctx.password_verifier()?.hash(input.password).await?;
    let mut users = USERS.write().await;
    if users.contains_key(&name) {
        return Err(AppErr::conflict("username taken"));
    }
    if users.len() >= 32 {
        return Err(AppErr::conflict("demo account limit"));
    }
    let id = (users.len() + 1).to_string();
    users.insert(name, User { id, hash });
    Ok(StatusCode::CREATED)
}

async fn login(ctx: AppCtx, Json(input): Json<Credentials>) -> Result<String, AppErr> {
    let name = input.username.trim().to_ascii_lowercase();
    let user = USERS.read().await.get(&name).map(|u| (u.id.clone(), u.hash.clone()));
    let hash = user.as_ref().map(|(_, hash)| hash.clone());
    let check = ctx.password_verifier()?.verify_and_upgrade(input.password, hash).await?;
    let (id, _) = user.filter(|_| check.is_valid()).ok_or_else(AppErr::unauthorized)?;
    let issued = ctx.auth_sessions()?.issue_token(AuthPrincipal::new(id), LoginOptions::default()).await?;
    Ok(issued.token.expose_secret().to_owned())
}

async fn me(ctx: AppCtx) -> Result<String, AppErr> {
    Ok(format!("{}\n", ctx.require_identity().await?.subject()))
}

async fn logout(ctx: AppCtx) -> Result<StatusCode, AppErr> {
    let identity = ctx.require_identity().await?;
    ctx.auth_sessions()?.revoke_current(&identity).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(kxed::plugins::security::SecurityPlugin::new())
        .plugin(AuthPlugin::new().with_store(MemoryAuthStore::new(128)?, Accounts))
        .routes(|router| {
            router
                .route("/register", post(register))
                .route("/login", post(login))
                .route("/me", get(me))
                .route("/logout", post(logout));
        })
        .run()
        .await
}
```

## 验证

运行 `cargo run`，另开终端执行请求。

```bash exec
base=http://127.0.0.1:8080
json='content-type: application/json'
curl -s -o /dev/null -w '%{http_code}\n' -H "$json" -d '{"username":"Alice","password":"correct horse battery"}' "$base/register"
curl -s -o /dev/null -w '%{http_code}\n' -H "$json" -d '{"username":"alice","password":"correct horse battery"}' "$base/register"
curl -s -o /dev/null -w '%{http_code}\n' -H "$json" -d '{"username":"bob","password":"short"}' "$base/register"
curl -s -o /dev/null -w '%{http_code}\n' -H "$json" -d '{"username":"alice","password":"wrong horse battery"}' "$base/login"
TOKEN=$(curl --fail --silent -H "$json" -d '{"username":"ALICE","password":"correct horse battery"}' "$base/login")
curl --fail --silent -H "authorization: Bearer $TOKEN" "$base/me"
curl -s -o /dev/null -w '%{http_code}\n' -X POST -H "authorization: Bearer $TOKEN" "$base/logout"
curl -s -o /dev/null -w '%{http_code}\n' -H "authorization: Bearer $TOKEN" "$base/me"
```

首次创建 `Alice` 后，`alice` 会命中同一条账号记录，因此第二次注册返回 `409`。短密码在注册时返回 `422`，错误密码在登录时返回 `401`。大写的 `ALICE` 可以登录原账户，读取到 ID `1`。登出后原令牌失效。

```text output
201
409
422
401
1
204
401
```

短密码被拒绝后，`bob` 这个名字仍应可用。在同一进程中提交满足长度要求的密码，预期能正常创建账号。

```bash exec
curl --silent --output /dev/null --write-out '%{http_code}\n' -H 'content-type: application/json' -d '{"username":"bob","password":"correct horse battery"}' http://127.0.0.1:8080/register
```

```text output
201
```

连续重复请求遇到 `429` 时，等对应路径的限流额度恢复。注册和登录分别计数。如果第一行输出是 `409`，说明当前进程已经创建过该账号，重启示例后重试。演示中的同一组密码只用于本地练习。

## 接入业务账户

- 需要持久保存账号时，改用[关系数据库](05-database.md)，为规范化用户名加唯一索引。会话存储见[认证](07-auth.md#账户与会话存储)。
- 需要二次确认或动态口令时，见[确认密码与两步验证设置](07-auth.md#确认密码与两步验证设置)。

## 接入其他登录方式

- 用外部账号登录已有应用时，按[第三方登录](../../crates/plugins/docs/OAUTH.md)核对回调地址，消费一次性状态后再关联账号。不要仅凭同名邮箱合并用户。
- 让其他应用使用这里的账号时，由[授权服务器](../../examples/oauth-provider/README.md)签发令牌。把本篇的内存用户换成实际账号源，并定义停用账号、撤销会话和重新认证的行为。
