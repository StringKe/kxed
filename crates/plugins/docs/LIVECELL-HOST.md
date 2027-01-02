# 在应用中挂载 Livecell

Livecell 是服务端渲染的交互页面引擎：页面状态保存在服务端，浏览器回传交互，服务端更新页面。应用通过 `kxed::plugins::livecell` 挂载页面、WebSocket 和账户路由。先按[界面分层](README.md#livecell-分层)选择组件或后台。

## 快速上手

先决定宿主需要哪些路由。用 `kxed` 主包时，页面引擎启用 `livecell`，现成表格与表单用 `livecell-sdui`，管理后台用 `livecell-fly`。从[最小应用](../../../README.md#快速开始)开始，在主包的 `features` 中添加对应项。

下方计数器使用主包，在 `Cargo.toml` 中启用 `livecell` 即可。

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = ["livecell"] }
```

如果项目自行装配 `kxed-core` 宿主并需要 SDUI，改用以下依赖，导入路径分别从 `kxed_core` 和 `kxed_plugins` 开始。

```toml
[dependencies]
kxed-core = { git = "https://github.com/StringKe/kxed.git", branch = "main" }
kxed-plugins = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = ["livecell-sdui"] }
```

可选 feature 对照表：

| `kxed-plugins` feature | `kxed` 主包对应 feature | 开启的能力 |
| --- | --- | --- |
| `livecell-sdui` | `livecell-sdui` | 重导出 `kxed-livecell` 的 `sdui` 模块，并默认装载 SDUI 通知渲染器与内置三语文案 |
| `livecell-fly` | `livecell-fly` | 选入 [Fly](../../livecell/docs/FLY.md) 后台应用层与 `FlyAccountPlugin` 账户路由接线 |
| `livecell-fly-seaorm` | `livecell-fly-seaorm` | 提供基于 `SeaOrmPlugin` 连接池的 `FlyAccountPlugin::seaorm` 与 `database` 认证会话存储 |
| `livecell-object-store` | `livecell-object-store` | 导出基于 `ObjectStorePlugin` 的共享上传存储与预签名直传组件 `ObjectStoreUploads` |
| `livecell-auth`、`livecell-security`、`testing` | `auth`、`security`、`testing` | 分别对接认证、客户端真实 IP 限流与 `LiveBrowser` 端到端测试驱动 |

用 `kxed` 主包注册一个计数器页面。`render` 直接返回 `view!`，点击按钮后，Livecell 会用更新后的计数重新渲染页面。

<!-- 不编译：宿主接入示例会启动 HTTP 监听，本 README 未挂入 lib.rs doctest -->
```rust,ignore
use kxed::plugins::livecell::{
    view, ComponentEvent, EventCtx, LiveComponent, LiveError, LiveResult, LivecellPlugin,
    RenderCtx, RenderSsr,
};
use kxed::App;

#[derive(Default)]
struct Counter(u32);

impl LiveComponent for Counter {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        match event.target.as_str() {
            "inc" => {
                self.0 += 1;
                Ok(())
            }
            other => Err(LiveError::not_found(format!("unknown event {other}"))),
        }
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> impl RenderSsr {
        let count = self.0;
        view! {
            <section>
                <button type="button" data-livecell-click="inc">"Count: "{count}</button>
            </section>
        }
    }
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(LivecellPlugin::new().page("/", Counter::default)?)
        .run()
        .await
}
```

## 核心入口与职责

| 核心入口 | 关联配置前缀 | 职责 |
| --- | --- | --- |
| `LivecellPlugin` | `livecell.content_security_policy`、`livecell.assets.*`、`livecell.session_cookie.secure`、`livecell.recovery.*`、`livecell.forward.*` | 页面路由、CSP 下发与校验、资产交付、跨节点单跳代理与断线重挂 |
| `ObjectStoreUploads` | `livecell.uploads.*`、`object_store.s3.*` | 全集群共享对象存储上传、租户绑定 MAC 令牌与浏览器直传授权 |
| `FlyAccountPlugin`、`FlyAccounts` | `fly.accounts.*` | 登录、两步验证、通行密钥、模拟登录、单点登录与[账户命令](../../livecell/docs/FLY.md#账户运维命令) |
| `LiveProcedures`、`LivecellAppCtx` | 无 | 在组件回调中类型化调用 procedure（`ctx.call`）以及 Task、Event、Resident 能力 |

详细协议见 [Livecell 合同](../../livecell/docs/LIVECELL.md)、[SDUI 组件合同](../../livecell/docs/SDUI.md) 与 [Fly 合同](../../livecell/docs/FLY.md)，配置键默认值见 [配置参考](../../../docs/reference/CONFIGURATION.md)，多节点示例见 [livecell-cluster](../../../examples/livecell-cluster/README.md)。

## 宿主接线要点

### 同一进程区分官网与后台

在 `LivecellPlugin` 上用 `with_host("admin.example.com")` 或 `with_hosts` 指定后台域名。写主机名或 IP，不带协议、端口和路径。匹配时去掉请求端口。未配置时全局挂载，非法主机名在启动时报错。

域名命中时优先处理 Livecell 页面，未命中的路径仍可回到主路由。用同一路径分别请求官网和后台，再从后台域名访问一条普通 API，确认页面隔离和主路由都生效。见[域名与路由测试](../src/livecell/http/host_tests.rs)。

与 `AuthPlugin` 一起使用时，插件会把端点根路径及其 `/stream` 的 GET 请求登记为匿名，用于 WebSocket 握手、能力发现与 SSE 探测。POST 命令和上传路径仍需按身份规则校验。内置静态资源与语言切换路径另行登记。相同的系统路径不能再列入 `auth.required_paths`，见[匿名路径和预检](../src/livecell/public_paths.rs)。

### 身份、转发和资源

使用 Cedar 时，同一条 WebSocket 导航命令中的多次授权检查可以复用同一份实体闭包。下一条命令会重新读取实体，缓存范围与单次 HTTP 请求一致。

`LivecellPlugin` 在进程各生命周期阶段承担以下职责：

- **生命周期与指标**：`build` 期挂载 WebSocket 路由与能力发现端点并执行配置预检；`start` 期挂载页面 HTTP 路由、过期清扫协程与跨节点转发面；`drain` 期回收远端附着连接；`/metrics` 输出全套 `kxed_livecell_*` 指标（含未激活时的零值 `idle_metrics`）。
- **多实例转发（`auto`）**：`livecell.forward.enabled = "auto"` 仅在实例开启公网连接且配置或观测到 Fabric 集群时激活 Pinned tag 归址与 Relay 广播扇出（对入站帧执行严格准入，违规计入 `kxed_livecell_relay_total{outcome="rejected"}`，见 [Livecell 安全合同](../../livecell/docs/LIVECELL.md#9-安全合同)）。
- **跨节点恢复（`auto`）**：`livecell.recovery.enabled = "auto"` 在 Fabric 集群、`server.role = "web"` 或 `server.multi_process = true` 下均自动启用（不依赖 Fabric 转发），并优先从 `app.key` / `app.previous_keys` 派生跨节点共享恢复密钥（多进程缺少 `app.key` 时启动告警）；重挂成功后向可见节点尽力发送绑定会话的旧页 Retire 摘除消息。
- 安装 `AuthPlugin` 后，页面跳转、重挂、事件、查询和上传会复查身份。跨节点请求由持有页面的节点核对会话。
- **页面 CSP 与客户端 IP**：页面响应默认写入 `livecell.content_security_policy`（`REQUIRED_CSP`），`build` 期拦截封死脚本/样式或放行 `'unsafe-inline'`/`'unsafe-eval'` 脚本的危险策略；准入限流与登录限流统一读取 `SecurityPlugin` 按 `security.trusted_proxy` 还原的 `ClientIp`。
- **多语言协商**：通过 `with_messages(&MESSAGES)` 合并应用与内置文案，或用 `with_catalog` 替换完整目录，与 `I18nPlugin` 共用 `i18n.default_locale`、`i18n.supported` 及 `RequestLanguage` 提取器；首屏先读 `kxed_locale` cookie，没有时看 `Accept-Language`。用户通过 `POST {endpoint}/locale` 切换语言。
- **调用框架能力**：`LivecellAppCtx::call` 将后台 Task、Event、Resident 等调用错误按 `CallFailure` 分类映射为页面 `LiveError`（`into_live_error`）或 Fly `ResourceError`（`into_resource_error`，见 [页面动作调用 kxed 能力](../../livecell/docs/LIVECELL.md#页面动作调用-kxed-能力)）。

### 超时层次

Livecell 命令默认走 HTTP（`livecell.command_transport = "http"`），切到 `"websocket"` 后未建连或 `ack` 超时的命令仍回落 POST；上传与首屏挂载同样走 HTTP handler。这些请求都受 `server.http.handler_timeout` 约束。

单个 HTTP 命令、上传与首屏挂载从进入 runtime 到返回响应，最坏耗时是 `command_timeout` 加 100ms：等页锁与执行共享 `command_timeout`，超时摘页后再留 100ms 判定余量。`LivecellPlugin` 在 `config check` 与启动期校验 `server.http.handler_timeout` 不小于这个上界，不足时拒绝启动，错误信息给出两个值。默认 `command_timeout = 20s` 对应 `handler_timeout >= 20.1s`，`server.http.handler_timeout` 默认 `30s` 满足。不注入 handler 时限的自建宿主跳过这项判定。

三层超时从外到内应满足：

```text
反向代理读超时 > server.http.handler_timeout >= command_timeout + 100ms
```

- 反向代理先超时，浏览器先收到 504，服务端命令仍可能在 `command_timeout` 内完成并提交。需要更长的命令时同时调大 `LivecellLimits::command_timeout`（经 `LivecellPlugin::with_limits`）、`server.http.handler_timeout` 和反向代理超时。
- 已建立 WebSocket 连接上的命令不经过 HTTP handler，不受 `handler_timeout` 约束；由于默认传输与回落路径都会走 HTTP，这项校验始终生效。
- 耗时超过命令期限的业务应改为立即返回并交给持久任务，不要靠放大三层超时硬等。

## 调用 procedure

`LivecellPlugin::start` 自动为运行时注入 `ProcedureRunner`。组件在 `MountCtx`、`EventCtx` 与 `QueryCtx` 中引入 `LiveProcedures` 后，可直接写 `ctx.call(rename_note, input).await?`（SDUI 的 `ActionSet` 与 Fly 的 `ResourceAction::run` 共用同一通道，不支持流式 procedure）：

- **单次会话核对**：每次组件回调向认证存储核对一次 `IdentityResolution` 并在本次回调的 Policy、导航与 procedure 调用间复用；无会话记录的纯 JWT 凭据在启用认证存储时直接按 `Forbidden` 拒绝，存储故障返回 503 `Unavailable`（`authentication_unavailable`）。
- **表单字符串自动转型**：调用前按目标 procedure 的输入 JSON Schema，将浏览器提交的字符串自动转为整数、浮点数、布尔值（`true/yes/on/1` 与 `false/no/off/0`）、`null` 或 JSON 数组。
- **类型与校验违例合并**：转型失败生成 `type` 规则违例，与 `garde` 校验违例合并为同一次 422 响应，并经 `sdui_field_path` 统一映射为点分字段路径写入 `LiveError.fields`；`FormState::validate` 即时校验仅展示用户已触碰字段的错误。
- **直传文件令牌互通**：开启 `with_object_store_uploads()` 时同步发布 `Arc<dyn UploadService>`，`upload.begin` 在 `<prefix>/_rpc/` 下签发受 `livecell.uploads.direct_max_bytes` 约束的直传 PUT 地址，与页面 `UploadRef` 共用同一套绑定租户的签名密钥。

## 对象存储上传边界

多实例部署时，`UploadHandler` 必须写入共享存储，并声明 `.locality(UploadLocality::Shared)`。声明进程内存储会让集群启动失败。运行期间加入集群时，检查 `kxed_livecell_upload_store_degraded` 是否为 1。

主包启用 `livecell-object-store` 并注册 [ObjectStorePlugin](OBJECT-STORE.md)，再调用 `LivecellPlugin::with_object_store_uploads()`。仅开启 `object-store` 不会导出上传适配器。

- **对象路径与令牌密钥**：文件以 `PutMode::Create` 写入 `<prefix>/<page>/<snowflake-id>-<清洗后文件名>`；返回的令牌格式为 `<对象 key>/<MAC>`，密钥默认从 `app.key` 派生（可用 `livecell.uploads.token_key` 与 `previous_token_keys` 独立管理）并绑定上传者租户。
- **超时清理与镜像回滚**：存储超时或 5xx 返回带 `Retry-After` 的 503，并由托管任务 `livecell-upload-late-write` 回收迟到落盘的对象（见 [部署硬约束](../../livecell/docs/LIVECELL.md#84-部署硬约束)）；启用 `mirror_to` 且镜像写入失败时立即删除主存储对象并返回 500。
- **浏览器直传**：`FileUpload::direct()` 通过 `/_livecell/upload/direct` 与 `/direct/complete` 先签发 `<prefix>/_staging/` 暂存 PUT 地址，上传完成后复制到正式路径并校验大小与魔数类型（详见 [直传对象存储](../../livecell/docs/LIVECELL.md#直传对象存储)）。

## Fly 账户接线

启用 `livecell-fly-seaorm` 后，`FlyAccountPlugin::seaorm(base, home, tables)` 返回 `PluginBundle` 组合体 `FlyDatabaseAccountPlugin`，通过 `App::bundle(...)` 展开为标准顶层 `SessionPlugin`、`AuthPlugin` 与 `FlyAccountPlugin` 并接入统一四表身份内核（`FlyIdentityService`）；也可直接用 `FlyAccountPlugin::with_identity` / `with_identity_realm` 挂载到已有 `IdentityPlugin` 的指定 Realm。自定义 `AccountService` 用 `FlyAccountPlugin::database`，自定义认证存储用 `FlyAccountPlugin::new`。

当不同租户需要不同的登录首页时，可在账户插件或数据库组合插件上调用 `.with_tenant_login_home("ops", "/t/ops/users")?`。若原 `home` 为 `/t/{tenant}/orders`，`ops` 租户登录、切换到该租户或从账户页返回时，默认进入用户页。有效的站内返回地址优先。指定的固定路径须在站内，并在 `{tenant}` 对应位置写明同一租户。其他租户仍用原模板。登录首页配置不授予页面权限。

- `base` 指定账户路由前缀。`home` 是登录后的站内地址，可包含 `{tenant}`。只公开确需匿名访问的账户路由。
- 租户、账户、成员和两步验证见 [Fly 账户命令](../../livecell/docs/FLY.md#账户运维命令)。

### 登录页面和账号操作

| 需求 | 账户插件入口 |
| --- | --- |
| 修改登录字段、说明与品牌 | `with_login_field`、`with_login_subheading`、`with_account_brand`。未覆盖品牌时继承所属面板的品牌及样式 |
| 插入局部内容或替换页面 | `with_render_hook`、`with_render_hook_weighted`、`with_sync_render_hook`、`with_page_override`；异步钩子回调中可直接调用 `ctx.form_card(key, form)` 绘制带当前页 CSRF 与语言的账户表单卡片（`key` 须在页面内唯一，见[账户钩子实现](../src/livecell/fly/customize.rs)） |
| 开放注册、通行密钥或 API 令牌 | `with_registration`、`with_passkeys`、`with_api_tokens`。临时暂停签发用 `with_token_issuance_paused` 并提供原因 |
| 指定外部登录页 | `with_external_login`。多个应用共享登录态时按下节配置单点登录 |

### 多个后台共享登录

总台负责登录，子站按业务要求选择共享会话或无状态票据。设置 `fly.toml` 中 `[accounts.sso]` 的 `enabled = true`。统一 `cookie_name`，跨子域共享时设置 `cookie_domain`。使用同域反向代理时可留空，让浏览器只向当前主机发送 Cookie。

| 部署方式 | 如何接入 | 验证信号 |
| --- | --- | --- |
| 共用会话 | 统一 `session_namespace` 及实际 SQL 或 Redis 存储。各应用用独立业务库时可用 `with_redis_sessions()` 配置共享 Redis 或 Valkey | 总台登录后能访问子站，撤销后子站不再接受原会话 |
| 独立业务库 | 开启 `stateless = true`，双方通过 `shared_key` 注入相同的标准 Base64 密钥，解码后至少 64 字节 | 子站无需访问总台业务库，可从票据恢复身份和租户 |
| 子站没有本地账号表 | 用 `FlyAccountPlugin::stateless_spoke(base, home)`，设置总台 `login_url`，按需传入 `principal_type` 和 `with_auth` | 登录与账号修改回到总台，子站继续执行本地资源鉴权 |

`login_url` 可以用 `{host}` 与 `{scheme}`。在 `allowed_redirect_hosts` 登记允许的主机。使用仅限当前主机的 Cookie 时，跨主机回跳会尝试改写到相同主机，无法安全改写则返回总台首页。见[多域名跳转测试](../src/livecell/fly/tests/sso_multihost.rs)与[不同数据库的登录测试](../src/livecell/fly/tests/sso_multi_db.rs)。

### 无状态会话续期与撤销

`stateless_idle_ttl_secs` 默认 604800 秒，`stateless_max_lifetime_secs` 默认至少 2592000 秒。空闲时间必须为正且不超过绝对期限。只指定 `stateless_ttl_secs` 时两者取同一固定值。设置滑动窗口后，省略绝对期限时取 30 天和空闲窗口中的较大值。

通过校验的票据剩余时间不超过空闲窗口的一半且仍能延长时，响应才刷新 Cookie。到期时间取「当前时间加空闲窗口」和绝对期限中较早的值。首次签发时间保持不变，续期不能绕过全端撤销时间。见[半程续期与登录回跳测试](../src/livecell/fly/tests/sso_sliding_expiry.rs)。

| `fly.toml` 的 `[accounts.sso.revocation]` 字段 | 默认值与处理 |
| --- | --- |
| `mode` | `auto` 在可用时接入 Mesh。要求跨应用撤销时选 `mesh`，缺少必要条件时启动失败。`off` 关闭此检查 |
| `hub_peer` | 优先使用本项，其次 `auth.sync.hub_peer`，最后为 `hub` |
| `cache_ttl_secs`、`timeout_ms` | 活跃状态缓存默认 15 秒，单次请求默认 1500 毫秒。推送撤销会提前失效 |
| `on_hub_unavailable` | 默认 `fail_closed`。缓存过期且无法核实时拒绝请求。选择 `fail_open` 会延后失联期间的撤销生效 |

`notify_sso_session_revoked` 只撤销一个设备会话，`notify_sso_user_revoked` 按时间撤销用户票据。`with_session_revoked_hook` 可把单会话退出关联到 [OIDC 登出投递](OAUTH-PROVIDER.md#登出与撤销)。同一用户的并发核验会合并，发起请求被取消后后续请求可以重新检查。见[撤销与取消恢复测试](../src/livecell/fly/tests/sso_mesh_revocation.rs)。

### 应用切换器和启动器

1. 用 `with_accessible_apps` 登记 `AppLink` 候选项。运行中用 `set_registered_apps` 替换整组，或 `register_app` 追加一项。渲染时按 `Fly::App.Access` 检查当前用户的可见范围，目标应用仍需独立鉴权。构造 Cedar 策略时可用 `app_access_policies(&AppAccessPolicyConfig { .. })` 与 `scoped_app_admin_policies(app_slug)` 生成逐应用收敛规则，并在启动或测试期调用 `assert_no_wildcard_app_access` 拦截非超管角色的跨应用无资源约束通配放行，见[策略构造与校验](../src/livecell/fly/session/access/policies.rs)。
2. 要提供独立启动器，用 `FlyAccounts::app_launcher_router` 挂载页面，再用 `with_app_launcher` 设置切换器中的入口地址。`AppLauncherConfig` 的路径默认是根路径，和已有首页冲突时通过 `with_path` 指定其他地址。启用 `strict_production_urls` 后只接受非回环的 HTTPS 目标。
3. 多应用同步需同时开启 `livecell-fly` 与 `mesh`。用 `FlySwitcherHub` 和 `FlySwitcherSpoke` 分别调用 `register_on_app_state`，检查结果。总台可用 `with_allowed_peers` 限定可拉取和接收推送的子站。
4. 总台调用 `publish_entries` 并发扇出到全部在线子站健康副本并返回 `SwitcherPublishReport`，子站用 `pull_once` 主动拉取，或 `spawn_sync_task` 周期核对。切换器使用 「fly.switcher.apps」 与 「fly.switcher.updated」，和[授权清单](AUTH-SYNC.md)分开同步。见[入口过滤与权限测试](../src/livecell/fly/tests/switcher_sync.rs)。

## 跨进程 Mesh SPI

页面组件状态常驻在持有它的进程内存中。`N>1` 集群下接入节点通过 `mesh` 模块的 SPI 将请求单跳转发给归属节点，由上层宿主反向注入实现：

| SPI 类型 | 职责 |
| --- | --- |
| `OwnerId`、`PinnedTag` | 不透明进程标识句柄，以及编码进 page token 前缀的 8 字节进程代次归址标签 |
| `LivecellMesh`、`InstalledLivecellMesh` | 提供本机标识、存活集合订阅与分段 `tell` / `ask` 的网格接口及宿主注入槽（`N=1` 可用 `LocalLivecellMesh`） |
| `MeshInbound`、`MeshReply` | 路由头加净荷的两段式帧结构，构造时按 `MAX_MESH_HEADER` 与 `MAX_MESH_PAYLOAD` 校验容量 |
| `MeshAskError`、`MeshHandlerError` | 接入侧 7 类转发失败分类与归属侧脱敏错误封装 |

自定义宿主接入本插件时需完成四项对接：

1. 在插件 `build` 前按 `ProcessTopology` 注入 `InstalledLivecellMesh`（集群模式缺失则构建失败），并用编译期断言对齐 `MESH_WIRE_KIND`、`MAX_MESH_HEADER` 与 `MAX_MESH_PAYLOAD`。
2. 将 `MESH_WIRE_KIND` 的入站 `ask` 路由至 `LivecellInbound::on_ask_parts`，`tell` 路由至 `LivecellForward::on_socket_tell`（均以 `LivecellInbound::owner_id()` 标识归属）。
3. 在 `/metrics` 端点调用 `LivecellForward::render_metrics`（未启用转发时调用 `idle_metrics`）。
4. 确保宿主 WebSocket 单帧上限不低于 64 KiB。
