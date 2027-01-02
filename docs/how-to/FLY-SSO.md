# 让多个 Fly 后台共用登录并互相切换

本篇在已经接好账户插件的 Fly 后台上启用跨应用单点登录，并在侧栏列出其他应用。账户插件的接法见[文章后台数据库版](../../crates/livecell/docs/FLY-GUIDE-DATABASE.md)。下文把签发登录态的应用叫总台，把接受它的其他应用叫子站。

## 跨应用统一登录态（SSO）

默认按应用隔离登录态。启用 SSO 时，在各应用的 `config/fly.toml` 中配置 `[accounts.sso]`，或调用 `FlyAccountPlugin::with_sso`、`FlyDatabaseAccountPlugin::with_sso`。

通过密钥管理系统向各应用注入同一个 `shared_key`（别名 `cookie_key`），采用标准 Base64 编码，解码后至少 64 字节。各应用可保留自己的 `app.key`。

下例用于无状态子站。总台省略 `login_url`。

```toml
[accounts.sso]
enabled = true
stateless = true
cookie_name = "kxed_sso"
cookie_domain = "example.com"
login_url = "https://hub.example.com/account/login"
allowed_redirect_hosts = ["hub.example.com", "miniapp.example.com"]
```

| 会话存储 | 配置 | 适用条件 |
| --- | --- | --- |
| 加密 Cookie | `stateless = true`，可用 `with_revocation_check` 自定义吊销检查 | 子站独立存储业务数据，验签后构建 `Viewer` 与 `ViewerProfile` |
| Redis 或 Valkey | 启用 `auth-redis`，用 `.with_redis_sessions()` 或 `auth.backend = "redis"`，会话后端选 `redis` 或 `cookie` | 各应用共用会话池和 `session_namespace`，可集中撤销 |
| SQL | 关闭无状态模式且未启用共享 Redis | 所有应用须共用 SeaORM 数据库。启动时有 `WARN` 提醒 |

### 配置回跳和表单提交

- 单域反代省略 `cookie_domain`。仅在可信子域间共享 Cookie。`next` 只接受站内路径或 `allowed_redirect_hosts` 允许的 HTTP、HTTPS 地址，非法值返回 400。
- 白名单可写精确主机、IPv6 或 `*.example.com`。仅 `KXED_ENV=local` 允许 CIDR 和 `private`（localhost、回环、RFC 1918 与 `100.64.0.0/10`），其他环境预检和启动都会拒绝。
- 多入口可用 `{scheme}://{host}:18000/account/login`。子站按当前请求展开 `login_url`，跳转和 CSP 的 `form-action` 共用校验结果。未获允许的 Host 不会加入 CSP。
- `LivecellPlugin::with_hosts` 限定后台主机时，SSO 只作用在这些主机上：`form-action` 追加、`/account/*` 路由、登录跳转与账户 Cookie 都不出现在其他主机。C 端与机器主机保留应用自己的 CSP，`/account/login` 交给应用路由，未注册时返回 404，未登录的页面导航返回 401，不跳到总台。未调用 `with_hosts` 时全部主机都按后台处理。
- 仅限当前主机的 Cookie 无法跨域。若 `next` 指向其他主机，总台用当前主机替换目标主机，保留端口和路径。再次校验失败时记录 `WARN` 并回到总台默认页。
- 表单 POST 登录或两步验证完成后，同源回跳继续返回 303，跨端口或跨子域回跳返回 200 同源过渡页（`<meta http-equiv="refresh" content="0;url=...">` 并提供「立即跳转」按钮，无 JS 亦可完成跳转），复用登录页 `AccountPage` 卡片外观、宿主品牌与亮暗主题；文案通过 `fly-account-redirect-title`、`fly-account-redirect-heading`、`fly-account-redirect-detail`、`fly-account-redirect-progress` 与 `fly-account-redirect-action` 走 `Words` 多语言目录。

### 在侧栏显示其他应用

`login_url` 指向登录页。若使用授权同步，通过 `AuthPlugin::with_sync_manifest` 提交的 `AppAuthzManifest.admin_url` 可登记应用后台地址。要在侧栏展示入口，还需要向 `FlyAccounts` 提供应用清单。

启用 `mesh` 时，由总台将入口组装成 `SwitcherAppEntry`，用 `FlySwitcherHub::publish_entries` 并发扇出到各在线子站的全部健康副本（返回 `SwitcherPublishReport`），子站用 `FlySwitcherSpoke` 同步。生产环境填完整 HTTPS 地址。按[切换器与工作台](../../crates/livecell/docs/FLY.md#侧栏多应用切换器)核对清单、应用权限和面板权限。

构造多应用切换器的 `Fly::Action::"App.Access"` Cedar 策略时，用 `app_access_policies(&AppAccessPolicyConfig { .. })` 按目标应用和角色逐条生成放行规则，本应用管理员策略用 `scoped_app_admin_policies(app_slug)` 收敛到当前应用资源。启动或测试阶段可调用 `assert_no_wildcard_app_access` 探测非超管角色是否存在无资源约束的通配放行。

### 区分租户成员角色与应用岗位

总台在登录、通过两步验证或切换租户后签发加密 Cookie。子站可用角色写审计或选择业务分支，授权仍交给 `Authorizer`。

| 要读的内容 | 读取方法 |
| --- | --- |
| 无状态子站的租户成员角色 | `Viewer::roles()` 读取总台 `AccountService` 签发的角色，最多一个，例如 `owner` 或 `admin`，也可能是空列表。页面、POST、上传、导出与 `RequestViewer` 取值一致 |
| 有状态会话的成员角色 | `roles()` 返回 `None` 表示凭据未携带角色。按 `subject` 与 `tenant` 查询成员关系，不能据此判定用户没有角色 |
| 授权同步下发的应用岗位 | `AppRole::"<app>:<key>"` 不在 Cookie 里。用 `ctx.require_state::<Arc<CedarAuthorizer>>()?` 取引擎，调用 `store().load_closure(&[principal], now_us).await?` 读取主体及未过期的父实体，按 `AppRole` 类型筛选 |

### 验证子站退出与总台失联

总台和子站都注册 `MeshPlugin`，并让 `[accounts.sso.revocation]` 的 `mode` 保持 `auto` 或设为 `mesh`。`off` 会禁用远程核对。显式设为 `mesh` 而缺少插件时，启动失败。

| 操作或故障 | 预期结果 |
| --- | --- |
| 从无状态子站退出 | 子站通过 `kxed.sso.end_session` 将票据交给总台。总台验签后仅撤销对应会话，并经 Mesh `broadcast` 向其他子站的全部健康副本推送吊销事件。其他设备的会话不受影响 |
| 未接 Mesh、总台失联或票据缺少会话 ID | 子站清除本地会话和 SSO Cookie，停在提示页并提供总台链接。总台会话可能仍有效，直接访问登录页可能再次自动登录 |
| 单点登录后在子站签发密钥 | 只有带会话 ID 的已验证票据支持[一次性展示密钥](../../crates/livecell/docs/FLY.md#一次性展示密钥)。旧票据缺少编号时，先回总台重新登录 |
| 吊销检查无结论，`on_hub_unavailable = "fail_closed"`（默认） | 需要登录的页面和账户页返回 503 `authentication_unavailable`，保留 SSO Cookie，不跳转登录页 |
| 票据伪造、过期或已吊销 | 需要登录时跳转总台登录页 |

## 侧栏多应用切换器与运维管理页

用 `Panel::with_apps` 添加应用切换菜单。下例还注册设置、功能开关和审计页。设置和功能开关需要在主包的 `livecell-fly` 特性之外启用 `settings` 并注册 `SettingsPlugin`。可对照[运维面板入口](../../examples/fly-tenant/src/ops.rs)取得 `AppCtx`、账户和运行时。

<!-- 不编译：应用需声明 Billing 设置组，并在插件启动时提供 app、accounts 和 runtime -->
```rust,ignore
use kxed::plugins::livecell::fly::ops::AuditLogResource;
use kxed::plugins::livecell::fly::{AppLink, Panel};
use kxed::plugins::settings::{FeaturesPage, SettingsPage};

let settings = SettingsPage::<Billing>::new(app.clone());
let settings_gate = settings.clone();
let features = FeaturesPage::new(app);
let features_gate = features.clone();

Panel::new("ops", "/ops", accounts)
    .with_apps([
        AppLink::new("Orders", "https://orders.example.com/ops")
            .description("Order operations")
            .active(),
        AppLink::new("Billing", "https://billing.example.com/ops")
            .description("Invoices and payouts"),
    ])
    .authorized_page(
        "settings/billing",
        "Billing settings",
        move || settings.clone(),
        move |viewer| settings_gate.allows(viewer),
    )
    .authorized_page(
        "features",
        "Feature flags",
        move || features.clone(),
        move |viewer| features_gate.allows(viewer),
    )
    .resource(AuditLogResource::new())
    .register(&runtime)?;
```

- 切换应用时浏览器执行整页跳转。
- 设置页和功能开关页分别按 `Settings::Action::"ManageSettings"` 和 `Features::Action::"ManageFeatures"` 请求授权。`authorized_page` 根据 `allows` 决定是否显示导航。打开页面和写入时会再次检查权限。两页都可以用 `with_action` 指定其他动作。
- 启用 `SettingsPlugin::with_audit_log()` 后，功能开关变更会记录当前操作者。[审计日志页](../../crates/livecell/docs/FLY.md#操作审计日志页)按 `Ops::Action::"ManageOps"` 请求授权，可按类型、对象、记录标识、操作者和日期筛选。

[操作指南](README.md)
