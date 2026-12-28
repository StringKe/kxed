# 统一身份底座（`identity`）

`kxed::plugins::identity` 提供一套面向多 Realm、多认证因子与多终端的唯一四表身份内核，覆盖主体、外部标识、多因子凭据、会话、可选多租户扩展、开箱即用标准路由与存量旧表无损升级。

## 启用特性与注册

在应用 `Cargo.toml` 启用 `identity`（内存后端或自定义存储），或搭配 SQL 存储驱动启用 `identity-sql` / `identity-sqlite` / `identity-postgres` / `identity-mysql`；按需叠加 `auth-passkey`、`auth-otp`、`auth-oauth`、`auth-oauth-provider`、`auth-sync`、`settings`、`livecell-fly`。

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = ["identity-sqlite", "seaorm-migration"] }
```

<!-- 不编译：应用入口片段，需在 kxed 应用中构建 -->
```rust,ignore
use kxed::plugins::identity::IdentityPlugin;
use kxed::plugins::seaorm::SeaOrmPlugin;
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(SeaOrmPlugin::new())
        .plugin(IdentityPlugin::with_sql().with_routes_prefix("/api/auth"))
        .run()
        .await
}
```

## 四核心表与可选扩展表

SQL 后端（TiDB / MySQL 8 / PostgreSQL / SQLite）全部使用 63 位雪花主键（无 `AUTO_INCREMENT`）、`DATETIME(6)` UTC 时间戳、9 列可空审计字段、零物理外键与零 `UNIQUE(..., deleted_at)`；MySQL / TiDB 附带表级 `utf8mb4_unicode_ci`、键列显式 `utf8mb4_bin`/`ascii_bin` 排序规则及全量简体中文表/列/索引 `COMMENT`。

| 表名（默认前缀 `kxed`） | 职责 |
| --- | --- |
| `<p>_users` | 主体核（`realm_id`、`public_id`、`kind`、`status`、`security_stamp`、`revoked_before_at`、`preferred_locale`、`timezone`） |
| `<p>_user_identities` | 外部登录标识（`username`/`email`/`phone`/`oauth`/`telegram`），含 `uk_uid_scope_type_key`、`uk_uid_scope_type_erased_lock`、`uk_uid_active_slot` 三把唯一锁 |
| `<p>_user_credentials` | 多因子凭据（`password`/`totp`/`recovery_code`/`passkey`/`api_key`/`withdrawal_pin`），口令类凭据的 `lookup_hash` 恒为 `NULL` |
| `<p>_user_sessions` | Web / App / Guest 会话，含 `absolute_expires_at` 硬上限、`device_id`、`amr_json`、`impersonator_user_id` 与单设备唯一锁 |
| `<p>_user_auth_events`（可选） | 认证审计流，TiDB 下支持可选 `TTL` 自动过期 |
| `<p>_user_merges`（可选） | 主体合并台账（防环并强制旧主体会话 401） |
| `<p>_tenants` / `<p>_memberships` / `<p>_tenant_invitations`（可选） | `TenancyService` 多租户、成员与邀请令牌 |

业务 1:1 档案表（如 `<p>_user_profiles`）通过 `*_in_tx(&DatabaseTransaction, ...)` 与 `IdentityHooks` 同事务联动；内核表零 `SELECT *`，允许业务按需扩展列。

## 配置与多 Realm 策略

配置位于应用配置目录的 `identity.toml`（命名空间 `identity`），支持为每个 Realm 独立声明登录方式、Cookie 名称、会话时长与 3 档删除再注册策略：

- `Forbid`：删除或注销后永久禁止再次使用该标识注册。
- `ReopenOriginalAfterCooldown { cooldown_days }`：满冷静期后按轮换盲索引 `BlindIndexKeyRing` 恢复原 `user_id`（恢复软删自动触发清权钩子）。
- `AllowNewAccount { cooldown_days }`：满冷静期释放 `erased_lock_hash` 允许注册新账号，支持多轮「注册 -> 删号 -> 再注册」零唯一索引冲突。

启用 `settings` 时，独立只读循环 `identity-settings-sync` 在 `web`、`worker`、`all` 全角色持续拉取 `sync_runtime_overrides_from_settings`（默认跟随 `settings.refresh_interval`，可用 `IdentityPlugin::with_settings_sync_interval` 调整），热更新自助注册、邀请码准入、PAT 签发与强制 MFA 开关，无需重启进程；命令进程（如 `migrate up`）调用该函数直接返回，不读设置表；写库清理过期访客与会话的 `identity-cleanup` 仍只在 `worker` 与 `all` 角色运行并响应 `/drain/tasks` 排空。

## 标准路由、中间件与跨插件适配器

- **标准路由（`IdentityRoutes`）**：默认挂载 `/api/auth/*`，按 `IdentityPolicy` 自动开关注册、密码/OTP/Passkey/OAuth/游客登录、30 秒一次性 `SessionTicket` 换票、自助账户中心、设备管理、API Key、注销恢复与多租户接口；仅向 `AnonymousPaths` 登记公开入口，响应强制携带 `Cache-Control: private, no-store`。
- **会话中间件（`IdentitySessionMiddleware`）**：支持 `Cookie`、`Bearer` 与混合模式；多 Realm 使用独立 Cookie 互不清理；存储不可用时严格返回 HTTP `503` + `Retry-After: 1` + `authentication_unavailable`，绝不下发 `Set-Cookie` 误踢浏览器登录态。
- **跨插件适配**：内置 `IdentityAuthValidator`、`IdentityOAuthSubjectSource`（支持 `check_client_access` 与扩展吊销声明）、`IdentityHubPatVerifier`、`IdentityMcpAuthenticator`、`IdentityJsonRpcAuthenticator`、`CedarIdentitySubscriber`、以及面向 Fly 管理后台的 `FlyIdentityAdapter` 与 `IdentityApiTokenService`。
- **存量无损升级**：`kxed::plugins::identity::migrate` 提供旧 Fly 5 表自动探测与无损拆迁，以及旧 `kxed_oauth_identities` / `kxed_auth_passkeys` 幂等导入工具。

### 重新生成恢复码

登录后向 `POST /api/auth/totp/recovery-codes` 提交 `code`，填写验证器当前显示的 6 位动态码。成功后，`recovery_codes` 返回一批新恢复码，旧批次失效。请立即保存新码。

这个操作与登录共用动态码的时间步和账户失败计数。重复使用同一时间步的动态码或提交恢复码都会返回 401。被拒的恢复码仍可用于一次登录。触发限次时返回 429，按 `Retry-After` 等待后再提交新的动态码。

`POST /api/auth/password/change` 输错当前密码、`POST /api/auth/totp/confirm` 输错动态码，也计入同一份账户失败计数，触发限次时同样返回 429。

## 指标与错误码

低基数指标包括 `kxed_identity_auth_total`、`kxed_identity_sessions_issue_total` 与 `kxed_identity_sessions_revoke_total`。

| 错误码 | 含义 |
| --- | --- |
| `unauthenticated` | 未提供有效会话或令牌（HTTP 401） |
| `authentication_expired` | 会话或凭据已过期（HTTP 401） |
| `authentication_unavailable` | 认证存储临时不可用，客户端保留登录态稍后重试（HTTP 503） |
| `tenant_suspended` | 当前租户已停用（HTTP 403） |
| `identity_already_bound` | 外部标识已被其他主体绑定（HTTP 409） |
| `identity_retired` | 标识已按 `Forbid` 策略永久禁用（HTTP 403） |
| `account_erased_recently` | 账号处于注销冷静期内（HTTP 403） |
| `reopen_required` | 需走冷静期恢复原账号流程，不可新建账号（HTTP 409） |
| `last_identity_cannot_unbind` | 禁止解绑主体最后一把可用登录标识（HTTP 409） |
| `last_manager_protected` | 禁止降权、停用或删除最后一位管理员（HTTP 409） |
| `required_actions_pending` | 需先完成强制改密或 MFA 绑定等半认证动作（HTTP 403） |
| `recent_auth_required` | 敏感操作需近期再次验证身份（HTTP 403） |
| `feature_disabled` | 当前策略或运行时开关已关闭该认证能力（HTTP 403） |
| `invalid_input` | 请求参数格式或取值不符合字段约束（HTTP 400） |
| `password_policy_violation` | 密码不满足长度、复杂度或历史复用策略（HTTP 422） |
| `identity_config_failed` | 身份配置或密钥环无效（HTTP 500） |
