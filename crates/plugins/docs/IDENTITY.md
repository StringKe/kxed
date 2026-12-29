# 统一身份（`identity`）

[官方插件](README.md) · [员工身份示例](../../../examples/identity-staff-oidc/README.md) · [多市场 C 端示例](../../../examples/identity-c-multi-region/README.md)

`kxed::plugins::identity` 用四张表管理用户、登录标识、凭据和会话。它支持多个 Realm（一组相互隔离的用户和登录规则，例如员工和客户各一组）、多种认证因子和终端，带可选的多租户扩展、一套标准路由，以及存量旧表的升级工具。

## 启用特性与注册

在应用 `Cargo.toml` 启用 `identity`（内存后端或自定义存储），或搭配 SQL 存储驱动启用 `identity-sql` / `identity-sqlite` / `identity-postgres` / `identity-mysql`；按需叠加 `auth-passkey`、`auth-otp`、`auth-oauth`、`auth-oauth-provider`、`auth-sync`、`settings`、`livecell-fly`。

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = ["identity-sqlite", "seaorm-migration"] }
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

SQL 后端支持 TiDB、MySQL 8、PostgreSQL 和 SQLite。所有表使用 63 位雪花主键（不用 `AUTO_INCREMENT`）、`DATETIME(6)` 的 UTC 时间戳和 9 个可空审计列，不建物理外键，也不建 `UNIQUE(..., deleted_at)`。MySQL 和 TiDB 上，表用 `utf8mb4_unicode_ci`，键列显式指定 `utf8mb4_bin` 或 `ascii_bin`，表、列和索引带简体中文 `COMMENT`。

| 表名（默认前缀 `kxed`） | 职责 |
| --- | --- |
| `<p>_users` | 主体核（`realm_id`、`public_id`、`kind`、`status`、`security_stamp`、`revoked_before_at`、`preferred_locale`、`timezone`） |
| `<p>_user_identities` | 外部登录标识（`username`/`email`/`phone`/`oauth`/`telegram`），含 `uk_uid_scope_type_key`、`uk_uid_scope_type_erased_lock`、`uk_uid_active_slot` 三把唯一锁 |
| `<p>_user_credentials` | 多因子凭据（`password`/`totp`/`recovery_code`/`passkey`/`api_key`/`withdrawal_pin`），口令类凭据的 `lookup_hash` 恒为 `NULL` |
| `<p>_user_sessions` | Web / App / Guest 会话，含 `absolute_expires_at` 硬上限、`device_id`、`amr_json`、`impersonator_user_id` 与单设备唯一锁 |
| `<p>_user_auth_events`（可选） | 认证审计流，TiDB 下支持可选 `TTL` 自动过期 |
| `<p>_user_merges`（可选） | 主体合并台账（防环并强制旧主体会话 401） |
| `<p>_tenants` / `<p>_memberships` / `<p>_tenant_invitations`（可选） | `TenancyService` 多租户、成员与邀请令牌 |

从旧版 Fly 账户表升级的部署，启动新版本前要先搬数据，见[升级步骤](../../../docs/how-to/UPGRADING.md#旧-fly-账户表迁到统一身份表)。

业务档案表（如 `<p>_user_profiles`）要和账号写入一起提交时，用 `SqlIdentityStore` 的 `*_in_tx(&DatabaseTransaction, ...)` 方法放进应用自己的事务。能接受提交后再处理时，订阅 `IdentityEvent::UserCreated`、`UserErased`、`UserDeleted`。内核表零 `SELECT *`，允许业务按需扩展列。

## 配置与多 Realm 策略

`IdentityPlugin` 依赖 `app.key` 加密动态码密钥和签发令牌。没有配置 `app.key`，也没有用 `with_keyring` 指定密钥环时，应用启动失败。生成方式见[加密配置](../../../docs/reference/CRYPTO.md#配置)。

配置位于应用配置目录的 `identity.toml`（命名空间 `identity`），支持为每个 Realm 独立声明登录方式、Cookie 名称、会话时长与 3 档删除再注册策略：

- `Forbid`：删除或注销后永久禁止再次使用该标识注册。
- `ReopenOriginalAfterCooldown { cooldown_days }`：满冷静期后按轮换盲索引 `BlindIndexKeyRing` 恢复原 `user_id`（恢复软删自动触发清权钩子）。
- `AllowNewAccount { cooldown_days }`：满冷静期释放 `erased_lock_hash` 允许注册新账号，支持多轮「注册 -> 删号 -> 再注册」零唯一索引冲突。

启用 `settings` 时，自助注册、邀请码准入、PAT 签发和强制 MFA 这几个开关可以热更新，不用重启进程。只读循环 `identity-settings-sync` 在 `web`、`worker`、`all` 三种角色上调用 `sync_runtime_overrides_from_settings`，默认间隔跟随 `settings.refresh_interval`，用 `IdentityPlugin::with_settings_sync_interval` 调整。`migrate up` 这类命令进程调用该函数时直接返回，不读设置表。

清理过期访客和会话的 `identity-cleanup` 需要写库，只在 `worker` 与 `all` 角色运行，并响应 `/drain/tasks` 排空。它每 600 秒跑一次。过期访客按 Realm 分开清理，范围是 `identity.policy.realms` 里的每个 Realm 加上 `default_realm`，各用各的 `expire_cleanup_days`，写 `0` 的不清理，每个 Realm 每次最多清 500 个。库里有、配置里没有的 Realm 不清理。过期会话不分 Realm，每次最多清 500 条。

### 顶层配置键

下表的键写在 `identity.toml` 里时省略 `identity.` 前缀，环境变量写成 `KXED__IDENTITY__BACKEND` 这样的形式。

| 配置键 | 缺省值 | 作用 |
| --- | --- | --- |
| `identity.backend` | `memory` | 存储后端，可填 `sql`（别名 `database`）。内存后端重启后数据全部丢失 |
| `identity.table_prefix` | `kxed` | SQL 表名前缀 |
| `identity.default_realm` | `default` | 标准路由使用的 Realm，1 到 64 字节。没写进 `identity.policy.realms` 时，清理任务也会处理它 |
| `identity.enable_auth_events_table` | `true` | 建认证审计表并写入流水 |
| `identity.enable_merges_table` | `false` | 建合并台账表。不开时 `merge_users` 返回 `feature_disabled` |
| `identity.enable_tenancy_tables` | `false` | 建多租户表并提供 `TenancyService` |
| `identity.auth_events_tidb_ttl_days` | 不设 | TiDB 上审计流水的自动过期天数 |
| `identity.session_read_cache_ttl_secs` | 不设 | 进程内会话读缓存秒数。撤销事件只清本实例的缓存，多实例下其他实例最多晚这么久才拒绝旧会话 |

`backend` 与构造器冲突时启动失败，例如代码写 `IdentityPlugin::with_sql()` 而配置写 `memory`。改用 `IdentityPlugin::new()` 可以只由配置决定后端。`with_config(..)` 传入整份配置后，插件不再读取 `identity.toml` 和环境变量。

### 策略键

`identity.policy` 下的键决定谁能注册、用什么登录、会话多长。时长单位都是秒，除非键名带 `days`。

| 配置键 | 缺省值 | 作用与限制 |
| --- | --- | --- |
| `identity.policy.self_registration_enabled` | `true` | 公开自助注册。关掉后 `register_by_admin` 仍可开户 |
| `identity.policy.invite_only` | `false` | 开启后公开注册一律拒绝。框架不核对邀请码，发码与开户由应用实现 |
| `identity.policy.protected_manager_roles` | `["owner", "admin"]` | 租户里受「最后一名管理员」保护的角色 |
| `identity.policy.identity_rules.<type>.enabled` | `true` | 该标识类型能否注册、绑定和登录。没有规则的类型按关闭处理 |
| `identity.policy.identity_rules.<type>.scope` | 见下 | 唯一范围：`{ kind = "global" }`、`{ kind = "by_realm" }` 或 `{ kind = "fixed", key = "region:in" }` |
| `identity.policy.identity_rules.<type>.single_active_per_user` | `true` | 一个用户在该类型下只能有一个生效标识 |
| `identity.policy.identity_rules.<type>.require_verify_on_signup` | 见下 | 注册时必须带已验证标记 |
| `identity.policy.identity_rules.<type>.auto_link_verified_oauth_email` | 见下 | 第三方登录带回[可信邮箱](#接入第三方登录与-passkey)时自动并到同邮箱账号 |
| `identity.policy.identity_rules.<type>.re_registration` | 见下 | 覆盖删号后再注册策略，例如 `{ mode = "allow_new_account", cooldown_days = 0 }` |

缺省只有 `username`、`email`、`phone` 三条规则。`username` 全局唯一且删号后禁止再注册，`email` 全局唯一并自动关联，`phone` 按 Realm 唯一且要求先验证。新增 `employee_no`、`telegram`、`google` 这类规则时，没写的字段取 `enabled = true`、`scope = global`、不要求验证。

删号与会话的键如下。

| 配置键 | 缺省值 | 作用与限制 |
| --- | --- | --- |
| `identity.policy.erasure.self_service_enabled` | `true` | 关掉后匿名化注销一律拒绝，后台调用同样被拒 |
| `identity.policy.erasure.default_delete_mode` | `erase_anonymize` | 另一个取值是 `soft_delete` |
| `identity.policy.erasure.default_re_registration` | 冷静 30 天后恢复原账号 | 取值见[配置与多 Realm 策略](#配置与多-realm-策略) |
| `identity.policy.erasure.reopenable_reasons` | `["member_request"]` | 只有这些删号原因的账号能恢复 |
| `identity.policy.sessions.web.transport` | `cookie_or_bearer` | 可填 `cookie` 或 `bearer` |
| `identity.policy.sessions.web.idle_ttl_secs` | `604800` | 空闲过期。必须大于 0 且不超过绝对过期 |
| `identity.policy.sessions.web.absolute_ttl_secs` | `2592000` | 绝对过期，续期不能越过它 |
| `identity.policy.sessions.web.sliding_renew_percent` | `50` | 剩余时间低于空闲期的这个百分比时续期 |
| `identity.policy.sessions.web.last_seen_throttle_secs` | `60` | 最后活跃时间的写库间隔 |
| `identity.policy.sessions.web.max_concurrent` | 不限 | 并发会话上限 |
| `identity.policy.sessions.web.overflow_policy` | `evict_oldest` | 超限时可填 `reject` 或 `replace_all` |
| `identity.policy.sessions.web.single_device_exclusive` | `false` | 新登录顶掉旧会话 |
| `identity.policy.sessions.web.cookie.name` | `kxed_sid` | 非 `default` 的 Realm 自动加 `_<realm>` 后缀。同级还有 `path`、`domain`、`same_site`、`secure`、`http_only`、`partitioned` |
| `identity.policy.sessions.app_device.idle_ttl_secs` | `2592000` | App 会话的空闲过期。同级的续期、并发和单机键与 `web` 相同 |
| `identity.policy.sessions.app_device.absolute_ttl_secs` | `15552000` | App 会话的绝对过期 |
| `identity.policy.sessions.app_device.bind_device_id` | `true` | 签发 App 会话必须带 `device_id` |
| `identity.policy.sessions.app_device.device_id_header` | `x-device-id` | 请求里携带设备号的头 |
| `identity.policy.sessions.guest.enabled` | `false` | 开启游客会话和 `/guest` 路由 |
| `identity.policy.sessions.guest.absolute_ttl_secs` | `31536000` | 游客的绝对过期。空闲过期缺省 30 天 |
| `identity.policy.sessions.guest.allow_upgrade_in_place` | `true` | 允许游客原地转正 |
| `identity.policy.sessions.guest.max_creations_per_ip_per_min` | `20` | 同一 IP 每分钟建游客上限 |
| `identity.policy.sessions.guest.expire_cleanup_days` | `30` | 未转正游客的清理天数，`0` 表示不清理 |
| `identity.policy.sessions.revoked_retention_days` | `7` | 已撤销会话保留天数 |
| `identity.policy.sessions.session_ticket_ttl_secs` | `30` | 一次性换票有效期，1 到 300 |
| `identity.policy.sessions.recent_auth_ttl_secs` | `600` | 近期验证的有效期 |

登录因子的键在 `identity.policy.credentials` 下。

| 配置键 | 缺省值 | 作用与限制 |
| --- | --- | --- |
| `identity.policy.credentials.password.enabled` | `true` | 密码登录与设密码 |
| `identity.policy.credentials.password.min_length` | `8` | 最小字符数。同级的 `require_uppercase`、`require_lowercase`、`require_digit`、`require_symbol` 缺省关闭 |
| `identity.policy.credentials.password.max_bytes` | `1024` | 密码最大字节数 |
| `identity.policy.credentials.password.argon2_memory_kib` | `19456` | 哈希内存。`argon2_iterations` 缺省 2，`argon2_parallelism` 缺省 1 |
| `identity.policy.credentials.totp.enabled` | `true` | TOTP 两步验证。`issuer` 缺省 `kxed` |
| `identity.policy.credentials.totp.recovery_code_count` | `8` | 一批恢复码的个数 |
| `identity.policy.credentials.totp.pending_ttl_secs` | `600` | 绑定未确认时的有效期 |
| `identity.policy.credentials.totp.required_for_roles` | `[]` | 按角色强制两步验证目前不生效，非空时启动失败，应删除该配置 |
| `identity.policy.credentials.passkey.enabled` | `true` | Passkey。`max_per_user` 缺省 32 且不超过 32，`challenge_ttl_secs` 缺省 300。还要[注册验证器](#接入第三方登录与-passkey)才会挂载路由 |
| `identity.policy.credentials.otp.enabled` | `true` | 验证码与魔法链接。`ttl_secs` 缺省 300，`cooldown_secs` 缺省 60 |
| `identity.policy.credentials.oauth.enabled` | `true` | OAuth、OIDC 与 Telegram。`state_ttl_secs` 缺省 600，`enforce_login_csrf_cookie` 缺省 `true`。还要[注册验证器](#接入第三方登录与-passkey)才会挂载路由 |
| `identity.policy.credentials.oauth.telegram_max_age_secs` | `300` | Telegram 登录数据的最大年龄 |
| `identity.policy.credentials.api_key.enabled` | `true` | API key 路由与签发 |
| `identity.policy.credentials.api_key.issuance_paused` | `false` | 暂停签发新 key，已签发的照常可用 |
| `identity.policy.credentials.api_key.max_ttl_days` | `90` | 有效期上限，1 到 90 |
| `identity.policy.credentials.api_key.max_active_per_user` | `20` | 每个用户的生效 key 上限 |
| `identity.policy.credentials.api_key.token_prefix` | `kx_pat_` | 明文 key 的前缀 |
| `identity.policy.credentials.api_key.allowed_abilities` | `[]` | 非空时只能签发清单里的能力 |
| `identity.policy.credentials.withdrawal_pin.enabled` | `false` | 提现 PIN |
| `identity.policy.credentials.withdrawal_pin.digits` | `6` | PIN 位数，4 到 12 |
| `identity.policy.credentials.withdrawal_pin.max_failures` | `5` | 连续输错这么多次后开始退避，至少为 1 |

### 按 Realm 覆盖

每个 Realm 写一节 `[identity.policy.realms.<realm>]`。节里的 `realm_id` 必填，缺了会导致配置解析失败。

| 配置键 | 缺省值 | 作用与限制 |
| --- | --- | --- |
| `identity.policy.realms.<realm>.default_kind` | `member` | 标准注册路由建出的账号类型 |
| `identity.policy.realms.<realm>.sessions` | 不设 | 写了就整体替换全局会话策略，节里没写的键回到类型缺省值，不继承全局值 |
| `identity.policy.realms.<realm>.identity_rules` | 空 | 按类型覆盖全局标识规则。`re_registration` 按被删账号所属的 Realm 取值，没写时沿用全局规则，再没有则取 `erasure.default_re_registration` |
| `identity.policy.realms.<realm>.login_identifiers` | 空 | 单输入框密码登录尝试的标识类型及顺序 |
| `identity.policy.realms.<realm>.passkey.rp_id` | 不设 | 该 Realm 的 Relying Party ID，同级还有 `rp_origin`、`rp_name`、`allowed_origins` |

### 插件方法

构造器有 `new()`、`with_memory()`、`with_sql()` 和 `with_store(..)`。其余方法按需叠加。

| 方法 | 作用 |
| --- | --- |
| `with_config(config)` | 用代码给出整份 `IdentityConfig` |
| `with_keyring(keyring)` | 指定加密密钥环。不指定时用应用的 `app.key` |
| `with_routes_prefix(prefix)`、`without_routes()` | 改标准路由前缀，或完全不挂载 |
| `with_tenancy()` | 启用 `TenancyService` 与多租户表 |
| `with_hooks(hooks)` | 注入风控和业务校验钩子 |
| `with_oauth_verifier(verifier)`、`with_passkey_verifier(verifier)` | [注册验证器](#接入第三方登录与-passkey)，对应的登录方式才可用 |
| `with_public_id_generator(generator)` | 换公开号发号器，缺省是随机数字 |
| `with_cleanup_interval(interval)` | 清理任务间隔，缺省 600 秒 |
| `with_settings_sync_interval(interval)` | 热开关的同步间隔 |

`IdentityHooks` 有五个钩子。`before_auth_action` 在认证动作前放行、要求补充步骤或拒绝。`before_erase_user`、`before_bind_identity`、`before_unbind_identity` 返回错误即可拦下操作。`on_reopen_clear_permissions` 在账号恢复后清掉旧权限。

热开关可以直接写入，不经过 `settings`：调用 `apply_runtime_overrides(&handle, overrides)`。覆盖项有 `self_registration_enabled`、`invite_only`、`api_key_issuance_paused`、`require_mfa_all` 和 `registration_blocked_realms`。启用 `settings` 时不要混用两种写法，下一次同步会用设置表整体覆盖，手工写入的值随之丢失。`require_mfa_all` 让没绑 TOTP 的账号在密码、验证码和第三方登录后先返回绑定挑战，Passkey 登录不受它影响。

## 在代码里操作账号

标准路由覆盖登录和账户中心。后台、运维命令和业务代码要操作账号时，取 `IdentityHandle`。它解引用到 `IdentityService`，下面的方法都直接在它上面调用。

<!-- 不编译：应用 handler 片段，需在 kxed 应用中构建 -->
```rust,ignore
let identity = ctx.require_state::<IdentityHandle>()?;
```

多数写操作要传 `AuditActorStamp`，它记录谁做的改动。系统任务用 `AuditActorStamp::system()`，员工操作用 `AuditActorStamp::new(Some(staff_id), Some("employee"))`。方法返回 `IdentityError`，在 handler 和命令里可以直接用 `?` 转成 `AppErr`。

服务方法不做授权检查。传入哪个 `user_id` 就操作哪个账号，调用前由应用确认操作人有权限。

### 后台开户、导入和首个管理员

`register_by_admin(RegisterRequest { .. })` 跳过公开注册开关和邀请模式，密码强度与标识唯一规则照旧。`list_users(realm, prefix, sort, offset, limit)` 按标识前缀分页查用户，`account_summary(user_id)` 返回标识、密码、TOTP、Passkey 和 PIN 的开通情况。

框架没有注册任何 `identity` 子命令。首个管理员要由应用自己的命令调用 `IdentityCliOps`：

<!-- 不编译：应用命令片段，需在 kxed 应用中构建 -->
```rust,ignore
use kxed::command::Record;
use kxed::plugins::identity::{AuditActorStamp, IdentityCliOps, IdentityHandle};
use kxed::prelude::*;

/// 创建首个管理员。
#[derive(Command)]
#[command(name = "identity bootstrap-admin")]
pub(crate) struct BootstrapAdmin {
    /// 用户名
    username: String,
}

impl Command for BootstrapAdmin {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let identity = ctx.require_state::<IdentityHandle>()?;
        let ops = IdentityCliOps::new((*identity).clone());
        let actor = AuditActorStamp::system();
        let boot = ops.bootstrap_admin("default", &self.username, None, &actor).await?;
        let mut record = Record::new().field("created", boot.created);
        if let Some(password) = boot.generated_password {
            record = record.field("password", password.expose_secret().to_owned());
        }
        Ok(record.into())
    }
}
```

同名用户已存在时命令什么也不改，`created` 为 `false`。初始密码只在这一次返回，首次登录要求改密。`IdentityCliOps` 另有 `import_user`、`list_users`、`revoke_user_sessions`、`rekey_secrets` 和只读的 `dry_run_check`。`import_user` 按第一个标识判断是否已存在，已存在时直接返回原账号，不更新资料。

`bootstrap_admin` 和 `import_user` 内部走 `register_by_admin`，关掉 `self_registration_enabled` 或打开 `invite_only` 后照常开户。

### 停用、封禁和恢复

`set_user_status(user_id, status, reason, actor)` 改账号状态。改成非 `Active` 时，全部会话和 API key 立即吊销，改回 `Active` 也不会还原它们。

<!-- 不编译：摘自 ../src/identity/tests/cases_09_12.rs，依赖测试夹具 -->
```rust,ignore
        .set_user_status(
            user.id,
            UserStatus::Suspended,
            Some("offboard".to_owned()),
            &AuditActorStamp::system(),
        )
        .await
```

### 删除账号和导出数据

`delete_or_erase_account` 吊销全部会话和凭据，再按每个标识的再注册策略处理。`mode` 传 `None` 时用配置的缺省模式。标准路由 `POST /api/auth/account/delete` 先检查[近期验证](#改密两步验证和近期验证)，再这样调用：

<!-- 不编译：摘自 ../src/identity/routes/account/mod.rs，依赖路由状态 -->
```rust,ignore
    let actor = AuditActorStamp::new(Some(current.user.id), Some("end_user"));
    let result = state
        .handle
        .delete_or_erase_account(DeleteAccountRequest {
            user_id: current.user.id,
            mode: req.mode,
            reason: req.reason.unwrap_or_else(|| "member_request".to_owned()),
            actor,
        })
        .await;
```

容易出错的地方有三处。

- 封禁中的账号不能删除，返回 `forbidden`。
- `reason` 决定以后能否恢复，风控删号要传 `reopenable_reasons` 之外的值。
- 软删后用 `set_user_status` 改回 `Active` 只恢复账号行，已抹掉的登录标识不会回来。要让用户重新登录，用 `reopen_erased_account`，或再调 `bind_identity`。

`reopen_erased_account(ReopenAccountRequest { .. })` 在冷静期满后恢复原来的 `user_id`。调用前应用必须已经核实对方持有该标识，例如验证码通过，服务方法只记录 `verified_source`。恢复后旧密码等凭据仍是吊销状态。同一标识在几个 Realm 都删除过时，任一 Realm 的策略是 `Forbid` 就不能恢复。

`export_user_snapshot(user_id)` 返回账号、标识、凭据元数据、活跃会话、租户成员关系和最近 100 条认证流水，不含密码哈希和令牌。标识是原文，不打码，交给本人以外的人之前要自己处理。标准路由是 `GET /api/auth/account/export`。

### 合并重复账号

`merge_users(from, to, evidence_type, reason, actor)` 把来源账号标记为 `merged` 并吊销它的会话。来源账号的密码、API key 等凭据不吊销，把它改回正常状态后这些凭据恢复可用。两个账号必须同在一个 Realm 且都处于正常状态，还要开启 `enable_merges_table`。

<!-- 不编译：摘自 ../src/identity/tests/cases_15_16.rs，依赖测试夹具 -->
```rust,ignore
        .merge_users(
            u_a.id,
            u_b.id,
            "verified_phone",
            "dedup",
            &AuditActorStamp::system(),
        )
        .await
```

合并只记台账，不搬数据。来源账号的登录标识仍挂在它名下，之后用这些标识登录会失败。订单等业务数据要由应用迁到目标账号，可以订阅 `IdentityEvent::UserMerged` 触发。读旧数据时用 `resolve_canonical_user_id(user_id)` 沿合并链找到当前账号。

### 游客账号

游客是还没有任何登录标识的账号。先开启 `identity.policy.sessions.guest.enabled`，再用 `create_guest_session` 建号并签发会话。用户留下邮箱或手机号时调 `upgrade_guest_in_place` 转正，`user_id` 不变，游客期间的业务记录不用迁移。

<!-- 不编译：摘自 ../src/identity/tests/cases_05_08.rs，依赖测试夹具 -->
```rust,ignore
        .upgrade_guest_in_place(
            g1.user.id,
            IdentityType::Email,
            "upgraded@example.com",
            None,
            Some(SecretString::from("UpgradePass#2026".to_owned())),
            Some("email_code"),
            &AuditActorStamp::system(),
        )
        .await
```

第六个参数是验证来源，传 `None` 时该标识记为未验证。`purge_expired_guests(realm, batch_size)` 删除该 Realm 里超过其 `expire_cleanup_days` 且没有活跃会话的游客，不动其他 Realm。这是物理删除，挂在游客名下的业务数据会失去账号。

### API key

API key 是给脚本和服务用的长期令牌。明文只在 `issue_api_key` 的返回值里出现一次，库里只存哈希。

<!-- 不编译：摘自 ../src/identity/tests/cases_15_16.rs，依赖测试夹具 -->
```rust,ignore
        .issue_api_key(IssueApiKeyRequest {
            user_id: user.id,
            label: "cidr-limited".to_owned(),
            abilities: vec!["sync:read".to_owned()],
            tenant_id: None,
            ttl: Duration::from_secs(86_400),
            allowed_cidrs: vec!["10.0.0.0/24".to_owned()],
            rate_limit_per_min: Some(1),
            on_behalf_of_allowed: false,
            actor: AuditActorStamp::system(),
        })
        .await
```

`abilities` 不能为空，`ttl` 不能超过 `max_ttl_days`。`verify_api_key(token, client_ip)` 返回账号与能力清单，能力是否够用由调用方判断。设了 `allowed_cidrs` 的 key 在拿不到客户端 IP 时一律拒绝。`revoke_api_key(user_id, key_id, actor)` 吊销单把 key，key 不属于该用户时返回 `false`。

单把 key 的每分钟限额按进程计数，多实例下总量按实例数放大。

### 提现 PIN

提现 PIN 是独立于登录密码的数字口令，用于资金类操作前的二次确认。启用配置后，`set_withdrawal_pin` 设置或替换，`verify_withdrawal_pin` 返回 `true` 或 `false`。

<!-- 不编译：摘自 ../src/identity/tests/cli_and_utils.rs，依赖测试夹具 -->
```rust,ignore
    h.service
        .set_withdrawal_pin(
            user.id,
            &SecretString::from("654321".to_owned()),
            &AuditActorStamp::system(),
        )
        .await
```

连续输错 `max_failures` 次后，`verify_withdrawal_pin` 按登录同样的阶梯退避，先等 2 秒，之后每错一次加倍，最长 300 秒。等待期间传正确的 PIN 也返回 `rate_limited`，验对后清零。PIN 的失败数与登录分开，登录成功不会清掉它。失败数只在本进程内，多实例下可试次数按实例数放大。

`set_withdrawal_pin` 不核对旧 PIN。标准路由 `POST /api/auth/pin/set` 在账号已有 PIN 时要求近期验证，首次设置不要求。自己写接口改 PIN 时，先调 `require_recent_auth`。

### 改密、两步验证和近期验证

`change_password(user_id, current, new, keep_session_id, is_must_rotate, actor)` 同时用于本人改密和后台重置。本人改密传当前密码，后台重置传 `None`。两种情况都会下线其他会话，`keep_session_id` 指定保留的那一条。

`require_recent_auth(session_id, realm_id)` 检查该会话是否在有效期内验证过身份，有效期缺省 600 秒，没有则返回 `recent_auth_required`。标准路由里删除账号、签发 API key 和修改已有的提现 PIN 会做这项检查，应用自己的敏感操作要在 handler 里调用。记录只在本进程内，多实例下需要会话粘滞。

开启两步验证、登记 Passkey 和自助绑解绑标识的标准路由也做这项检查，因为加上一种登录手段就能通过后面的确认。账号没有密码、两步验证和已验证的手机、邮箱时放行，否则它永远加不上第一种。这类账号的会话被盗时，拿到会话的人可以加上自己的登录手段。

`POST /api/auth/recent-auth/confirm` 通过后记录这个时间，请求体按账号情况三选一。

| 账号 | 请求体 |
| --- | --- |
| 设过密码 | `{ "password": "..." }` |
| 开了两步验证 | `{ "totp_code": "..." }`，填 6 位动态码或一个恢复码 |
| 两样都没有，绑定了已验证的手机或邮箱 | `{ "otp_code": "...", "identity_id": "..." }`，`identity_id` 取自 `GET /api/auth/me` 的 `identities` |

验证码要以 `OtpPurpose::RecentAuth` 用途签发，登录用的验证码不能代替。标准路由 `POST /api/auth/otp/send` 只签发，不投递，也不返回验证码。应用用 `RouteSlot::OtpSend` 换成自己的接口，调用 `send_otp(OtpPurpose::RecentAuth, ..)` 后把返回的 `code` 发给用户。设过密码或开了两步验证的账号提交 `otp_code` 会得到 `forbidden`。

- 只绑定了第三方账号、没有已验证手机和邮箱的用户，先开两步验证，重新登录后用动态码确认。应用也可以用 `RouteSlot::RecentAuthConfirm` 换成自己的确认方式，核对通过后调 `mark_recent_auth(session_id)`。
- 没有绑定已验证手机或邮箱的游客做不了近期验证，可以直接删除账号，签发 API key 和修改已有 PIN 要先转正。

标准路由 `POST /api/auth/password/reset` 也只认已验证的手机和邮箱，未验证的返回 404。

两步验证的运维方法如下。

| 方法 | 用途 |
| --- | --- |
| `reset_totp(user_id, keep_session_id, actor)` | 用户丢了验证器时停用 TOTP 和全部恢复码 |
| `regenerate_recovery_codes(user_id, code, actor)` | 核对当前动态码后换一批恢复码 |
| `import_totp_secret(user_id, raw_secret, actor)` | 迁入旧系统的 TOTP 原始密钥，会覆盖现有绑定 |
| `rekey_encrypted_secrets(batch_size, actor)` | 换 `app.key` 后用新密钥重写已加密的凭据 |

换密钥时，先把旧密钥放进 `app.previous_keys`，再跑 `rekey_encrypted_secrets`，返回的 `unreadable` 为 0 才能移除旧密钥。删号账号的查重指纹也由这些密钥派生，且无法重写，移除旧密钥前要等相关冷静期结束。

### 紧急吊销

怀疑会话或 API key 大面积泄露时用 `emergency_revoke_realm`，一个 Realm 的全部会话立即下线，该 Realm 用户名下有效的 API key 一并吊销。其他 Realm 不受影响。

<!-- 不编译：摘自 ../src/identity/tests/cases_09_12.rs，依赖测试夹具 -->
```rust,ignore
        .emergency_revoke_realm("member", "incident_response", &AuditActorStamp::system())
        .await
```

返回值是受影响的用户数。正在签发的 key 落库后会再核对一次账号，发现已吊销就作废并返回 `conflict`。吊销的 key 不能恢复，用 key 的脚本和机器账号要重新签发。只有个别 key 泄露时改用 `revoke_api_key`。怀疑密码泄露时再调 `emergency_force_rotate_passwords(realm, actor)`，该 Realm 的用户下次登录必须改密。

### 绑定标识与自定义登录接口

`bind_identity`、`unbind_identity`、`rebind_identity` 管理登录标识。最后一个生效标识不能解绑。解绑后的标识仍占着唯一锁，别人不能注册走。标准路由缺省不挂载自助绑定，需要在 `IdentityRoutes` 上调用 `allow_self_service_identities()`。

自己写登录接口时，`login_with_password_auto` 按 Realm 的标识类型顺序解析单输入框。返回 `LoginOutcome::Authenticated` 表示已签发会话。返回 `Challenge` 表示还要过 TOTP 或改密，不能当作登录成功。`login_or_register_with_otp`、`complete_oauth_login` 和 `login_with_telegram` 也返回 `LoginOutcome`，开了两步验证的账号同样得到 `Challenge`。

验证码登录只认已验证的手机和邮箱。账号里那一行的 `verified_at` 为空时返回 `unauthenticated`，要先用 `bind_identity` 并传 `verified: true` 确认归属。

跨子域或 WebView 免密跳转用 `issue_session_ticket` 签发一次性票据，目标端用 `exchange_session_ticket` 换会话。票据只存在签发它的进程里，多实例下两次请求要落到同一实例。来源会话登出、过期或被吊销后，它签的票据不能再换。

登录失败退避与验证频控同样按进程计数。

### 接入第三方登录与 Passkey

这两种登录方式要由应用注册验证器。框架只管一次性的 `state` 与挑战、Login CSRF Cookie、账号匹配和会话签发，外部身份是否属实由验证器判断。没有验证器时，标准路由不挂载 `/oauth/{provider}/start`、`/oauth/{provider}/callback`、`/passkey/register` 和 `/passkey/login`，也不登记匿名放行，`complete_oauth_login` 与 Passkey 方法返回 `feature_disabled`。

默认验证器覆盖常见情况：

<!-- 不编译：需要应用自己的客户端 id 与密钥 -->
```rust,ignore
use kxed::plugins::auth::{OAuthClient, OAuthProviderConfig};
use kxed::plugins::identity::factors::{OAuthClientVerifier, WebauthnPasskeyVerifier};

let google = OAuthProviderConfig::google(client_id, Some(client_secret), Some(redirect_uri));
let oauth = OAuthClientVerifier::new(OAuthClient::new(http)).with_email_trusted_provider(google);

IdentityPlugin::with_sql()
    .with_oauth_verifier(Arc::new(oauth))
    .with_passkey_verifier(Arc::new(WebauthnPasskeyVerifier))
```

| 验证器 | 所需特性 | 做什么 |
| --- | --- | --- |
| `OAuthClientVerifier` | `auth-oauth` | 用授权码和 PKCE 校验值换令牌，再验 ID Token 与 `nonce`。没有 ID Token 时取 UserInfo |
| `WebauthnPasskeyVerifier` | `auth-passkey` | 按 Realm 的 `passkey` 配置核对来源、挑战、签名与计数，与 Fly 后台用同一种凭据记录 |

配置里写了 `google`、`apple`、`facebook` 或 `oidc` 的标识规则，或给 Realm 配了 `passkey`，却没有注册对应验证器时，启动日志会有一条警告。这里不让启动失败：两个开关缺省就是开的，Realm 的 `passkey` 配置也可能只给应用自己的登录接口用。

**提供商名**就是标识类型名：`google`、`apple`、`facebook`、`telegram`、`oidc:<名字>` 或 `external:<平台>:<站点>`。`OAuthProviderConfig` 的 `provider` 要写成同一个名字，自建 OIDC 写 `oidc:<名字>`。标识类型取自发起授权时记录的提供商名，邮箱、手机号、用户名和工号不能当提供商。

**可信邮箱**用于自动并号，同邮箱的已有账号会被直接登录。`with_provider` 登记的提供商不带可信邮箱。`with_email_trusted_provider` 在提供商返回 `email_verified` 为真时带上邮箱，只用于不允许用户自填邮箱就标成已验证的提供商。同邮箱账号的邮箱还没验证过时，框架先撤销该账号的全部凭据和会话，再交给邮箱的主人。

**回调**只收提供商跳回时的原始参数：`POST /api/auth/oauth/{provider}/callback` 的请求体是 `{ "code": "...", "state": "...", "device_id": "..." }`，`device_id` 可省略。返回与密码登录相同，可能是会话，也可能是两步验证挑战。

**Passkey** 分两步，请求体用 `step` 区分：

| 请求体 | 返回或作用 |
| --- | --- |
| `{ "step": "start" }` | `challenge_id`、`expires_at` 和 `options`。`options` 解码后交给 `navigator.credentials` |
| `{ "step": "finish", "challenge_id": "...", "credential": { .. } }` | `credential` 是浏览器返回的 `PublicKeyCredential` 序列化成的 JSON。登记时另带 `label` |

登录只支持可发现凭据（存在验证器里、不用先输入账号的 Passkey），发起时不收账号，也不返回任何凭据 id。登记时会要求验证器存成可发现凭据。登录成功直接签发会话，不再要求动态码，因为 Passkey 登录时已经验证过指纹、面容或 PIN。`rp_id` 必须是域名，不能是 IP。

**自己写验证器**时实现 `OAuthVerifier` 或 `PasskeyVerifier`。结果只能用框架传入的参数产出：`OAuthVerification::verified(external_sub)`、`PasskeyRegistrationCheck::verified(..)` 和 `PasskeyLoginCheck::verified(..)`。任何一步核对不通过都返回错误，不要返回降级的结果。下面这个验证器对接一个自有的换码服务：

<!-- 不编译：exchange 是应用自己的换码函数 -->
```rust,ignore
impl OAuthVerifier for PartnerVerifier {
    fn verify<'a>(
        &'a self,
        callback: &'a OAuthVerification,
    ) -> BoxFuture<'a, Result<OAuthProviderProfile, IdentityError>> {
        Box::pin(async move {
            let subject = self
                .exchange(&callback.code, &callback.authorization.code_verifier)
                .await
                .map_err(|_| IdentityError::Unauthenticated("code rejected".to_owned()))?;
            Ok(callback.verified(subject))
        })
    }
}
```

也可以用 `RouteSlot` 换成自己的 handler，这时身份核对全由 handler 负责。换了 `RouteSlot::OAuthCallback`，没有验证器也会挂载 OAuth 的两个端点；换了 `RouteSlot::PasskeyLogin` 或 `RouteSlot::PasskeyRegister`，只挂载换掉的那一个。

## 标准路由、中间件与跨插件适配器

- **标准路由（`IdentityRoutes`）**：默认挂载 `/api/auth/*`，按 `IdentityPolicy` 自动开关注册、密码/OTP/游客登录、30 秒一次性 `SessionTicket` 换票、自助账户中心、设备管理、API Key、注销恢复与多租户接口，OAuth 与 Passkey 还要先[注册验证器](#接入第三方登录与-passkey)；仅向 `AnonymousPaths` 登记公开入口，响应强制携带 `Cache-Control: private, no-store`。
- **会话中间件（`IdentitySessionMiddleware`）**：支持 `Cookie`、`Bearer` 与混合模式；多 Realm 使用独立 Cookie 互不清理；存储不可用时返回 HTTP `503`、`Retry-After: 1` 和 `authentication_unavailable`，并且不下发 `Set-Cookie`，浏览器的登录状态因此不会被清掉。
- **跨插件适配**：内置 `IdentityAuthValidator`、`IdentityOAuthSubjectSource`（支持 `check_client_access` 与扩展吊销声明）、`IdentityHubPatVerifier`、`IdentityMcpAuthenticator`、`IdentityJsonRpcAuthenticator`、`CedarIdentitySubscriber`、以及面向 Fly 管理后台的 `FlyIdentityAdapter` 与 `IdentityApiTokenService`。
- **存量数据升级**：`kxed::plugins::identity::migrate` 自动探测旧版 Fly 的 5 张表并迁移到新表，数据不丢。它还能把旧的 `kxed_oauth_identities` 和 `kxed_auth_passkeys` 导入进来，重复执行结果不变。

### 重新生成恢复码

登录后向 `POST /api/auth/totp/recovery-codes` 提交 `code`，填写验证器当前显示的 6 位动态码。成功后，`recovery_codes` 返回一批新恢复码，旧批次失效。请立即保存新码。

这个操作与登录共用动态码的时间步和账户失败计数。重复使用同一时间步的动态码或提交恢复码都会返回 401。被拒的恢复码仍可用于一次登录。触发限次时返回 429，按 `Retry-After` 等待后再提交新的动态码。

`POST /api/auth/password/change` 输错当前密码、`POST /api/auth/recent-auth/confirm` 输错密码、动态码、恢复码或验证码、`POST /api/auth/totp/confirm` 输错动态码，也计入同一份账户失败计数，触发限次时同样返回 429。`POST /api/auth/mfa/verify` 与 `POST /api/auth/totp/disable` 在限次期间也返回 429，不再核对提交的码。没开两步验证的账号密码验对即清零；开了的要等动态码或恢复码验对才清零，只验对密码不清。

## 指标与错误码

低基数指标包括 `kxed_identity_auth_total`、`kxed_identity_sessions_issue_total`、`kxed_identity_sessions_revoke_total` 与 `kxed_identity_login_limit_saturation_total`。

| 错误码 | 含义 |
| --- | --- |
| `unauthenticated` | 未提供有效会话或令牌（HTTP 401） |
| `authentication_expired` | 会话或凭据已过期（HTTP 401） |
| `authentication_unavailable` | 认证存储临时不可用，客户端保留登录态稍后重试（HTTP 503） |
| `invalid_login_challenge` | 挑战令牌、一次性换票或邀请令牌无效或过期（HTTP 401） |
| `forbidden` | 当前主体无权执行操作（HTTP 403） |
| `tenant_suspended` | 当前租户已停用（HTTP 403） |
| `not_found` | 资源或主体不存在（HTTP 404） |
| `conflict` | 并发写入冲突（HTTP 409） |
| `rate_limited` | 登录、注册、建游客或验证超出限流配额（HTTP 429，带 `Retry-After`） |
| `identity_already_bound` | 外部标识已被其他主体绑定（HTTP 409） |
| `identity_retired` | 标识已按 `Forbid` 策略永久禁用（HTTP 409） |
| `account_erased_recently` | 账号处于注销冷静期内（HTTP 409） |
| `reopen_required` | 需走冷静期恢复原账号流程，不可新建账号（HTTP 409） |
| `last_identity_cannot_unbind` | 禁止解绑主体最后一把可用登录标识（HTTP 409） |
| `last_manager_protected` | 禁止降权、停用或删除最后一位管理员（HTTP 409） |
| `required_actions_pending` | 需先完成强制改密或 MFA 绑定等半认证动作（HTTP 403） |
| `recent_auth_required` | 敏感操作需近期再次验证身份（HTTP 403） |
| `feature_disabled` | 当前策略或运行时开关已关闭该认证能力（HTTP 403） |
| `invalid_input` | 请求参数格式或取值不符合字段约束（HTTP 400） |
| `password_policy_violation` | 密码不满足长度、复杂度或历史复用策略（HTTP 400） |
| `identity_config_failed` | 身份配置或密钥环无效（HTTP 500） |
