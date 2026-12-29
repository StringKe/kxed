# 多市场 C 端统一身份示例

在单个服务内同时运行 `c_global`（`/global/auth`）与 `c_in`（`/in/auth`）两个独立 C 端市场 Realm，演示独立 Cookie 隔离、游客惰性建号与原地转正、30 秒一次性 `SessionTicket` 换票、OTP 验证码登录、OAuth Login CSRF 校验及账号注销恢复。

## 启动

在仓库根目录启动。该示例使用内存身份存储与固定演示密钥，只适合本机演练。`/demo/otp/issue` 仅用于本机演练回显验证码，生产环境应通过短信或邮件通道投递。

```bash
cargo run --locked -p kxed-example-identity-c-multi-region
```

## 验证

另开终端依次演练游客转正、换票和 OTP 登录。

### 游客转正与 30 秒换票

在 `c_global` 创建游客并保存 Cookie，随后原地绑定邮箱转正，再换取一次性 `SessionTicket`。

```bash
curl --fail -s -c /tmp/kxed-global.cookies -X POST \
  -H 'Content-Type: application/json' \
  -d '{"preferred_locale":"en"}' \
  http://127.0.0.1:8080/global/auth/guest | jq '{id: .user.id, kind: .user.kind}'

curl --fail -s -b /tmp/kxed-global.cookies -X POST \
  -H 'Content-Type: application/json' \
  -d '{"identity_type":"email","identifier":"alice@example.com","password":"StrongPassword!123"}' \
  http://127.0.0.1:8080/global/auth/guest/upgrade | jq '{id: .user.id, kind: .user.kind}'

ticket="$(curl --fail -s -b /tmp/kxed-global.cookies -X POST \
  -H 'Content-Type: application/json' \
  -d '{"audience":"https://game.example.com"}' \
  http://127.0.0.1:8080/global/auth/session/ticket | jq -er .ticket)"

curl --fail -s -X POST -H 'Content-Type: application/json' \
  -d "{\"ticket\":\"$ticket\",\"audience\":\"https://game.example.com\"}" \
  http://127.0.0.1:8080/global/auth/session/exchange | jq '{id: .user.id, session: .session.id}'
```

### 印度市场 OTP 登录

在 `c_in` 市场签发并验证手机号 OTP。首次验证会自动注册账号。

```bash
code="$(curl --fail -s -X POST -H 'Content-Type: application/json' \
  -d '{"realm_id":"c_in","identity_type":"phone","identifier":"+919876543210"}' \
  http://127.0.0.1:8080/demo/otp/issue | jq -er .code)"

curl --fail -s -c /tmp/kxed-in.cookies -X POST -H 'Content-Type: application/json' \
  -d "{\"identity_type\":\"phone\",\"identifier\":\"+919876543210\",\"code\":\"$code\",\"allow_auto_register\":true}" \
  http://127.0.0.1:8080/in/auth/otp/verify | jq '{id: .user.id, realm: .user.realm_id}'
```

### Google 登录

`src/lib.rs` 的 `google_verifier` 用 `OAuthClientVerifier` 登记了 Google。要在本机走通，把里面的客户端 id、密钥与回调地址换成 Google 控制台里登记的值；前端拿到提供商跳回的 `code` 与 `state` 后，提交给 `POST /global/auth/oauth/google/callback`。

### 测试范围

集成测试覆盖双 Realm Cookie 隔离、游客转正、一次性换票防重放、OTP 自动注册、OAuth Login CSRF 校验与授权码验证（测试里换成假提供商）及 `ReopenOriginalAfterCooldown` / `AllowNewAccount` 删号策略。注销走 `POST /global/auth/account/delete` 与 `POST /in/auth/account/delete`，之前要先调用同前缀下的 `POST /recent-auth/confirm`：`c_global` 的账号有密码，提交密码；`c_in` 的账号只有手机号，向 `/demo/otp/issue` 要一个 `purpose` 为 `recent_auth` 的验证码再提交。注销后，`c_global` 的邮箱账号经演示端点 `POST /demo/reopen` 恢复原用户 ID，`c_in` 的手机号重新注册得到新用户 ID，完整请求见[集成测试](src/tests.rs)。更多机制见[统一身份底座](../../crates/plugins/docs/IDENTITY.md)。

```bash
cargo test --locked -p kxed-example-identity-c-multi-region
```

## 源码

[Cargo.toml](Cargo.toml) · [src/lib.rs](src/lib.rs) · [src/main.rs](src/main.rs) · [src/tests.rs](src/tests.rs)
