# Livecell 宿主接入插件

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

`kxed-plugins` 将 `kxed-livecell` 组件运行时接入 `kxed` 实例的生命周期、HTTP 路由、WebSocket 通道、权限复核与多实例转发网格。日常使用 `kxed` 主包开发时，开启 `livecell`、`livecell-sdui` 或 `livecell-fly` feature 后直接从 `kxed::plugins::livecell` 导入全部入口。

## 快速上手

日常应用启用主包 `kxed = { version = "0.0.19-alpha", features = ["livecell-sdui"] }` 即可（见[仓库 README 快速开始](../../../README.md#快速开始)）。脱离 `kxed` 主包单独组装 `kxed-core` 宿主时，在 `Cargo.toml` 中声明：

```toml
[dependencies]
kxed-core = "0.0.19-alpha"
kxed-plugins = { version = "0.0.19-alpha", features = ["livecell-sdui"] }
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
| `FlyAccountPlugin`、`FlyAccounts` | `fly.accounts.*` | 后台登录、TOTP 两步验证、会话绑定、模拟登录与 15 条 `fly` CLI 运维命令 |
| `LiveProcedures`、`LivecellAppCtx` | 无 | 在组件回调中类型化调用 procedure（`ctx.call`）以及 Task、Event、Resident 能力 |

详细协议见 [Livecell 合同](../../livecell/docs/LIVECELL.md)、[SDUI 组件合同](../../livecell/docs/SDUI.md) 与 [Fly 合同](../../livecell/docs/FLY.md)，配置键默认值见 [配置参考](../../../docs/CONFIGURATION.md)，多节点示例见 [livecell-cluster](../../../examples/livecell-cluster/README.md)。

## 宿主接线要点

使用 Cedar 时，同一条 WebSocket 导航命令中的多次授权检查可以复用同一份实体闭包。下一条命令会重新读取实体，缓存范围与单次 HTTP 请求一致。

`LivecellPlugin` 在进程各生命周期阶段承担以下职责：

- **生命周期与指标**：`build` 期挂载 WebSocket 路由与能力发现端点并执行配置预检；`start` 期挂载页面 HTTP 路由、过期清扫协程与跨节点转发面；`drain` 期回收远端附着连接；`/metrics` 输出全套 `kxed_livecell_*` 指标（含未激活时的零值 `idle_metrics`）。
- **多实例转发与重挂（`auto`）**：当 `livecell.forward.enabled` 不为 `false` 且实例开启公网连接时，启动即建好转发器，并在开启了 `fabric.discovery.mode`、配置了 `fabric.seeds` 或运行期首次观测到集群成员时自动激活 Pinned tag 归址、Relay 广播扇出（对入站帧执行严格准入，违规计入 `kxed_livecell_relay_total{outcome="rejected"}`，见 [Livecell 安全合同](../../livecell/docs/LIVECELL.md#9-安全合同)）以及 `livecell.recovery` 快照重挂；重挂成功后向可见节点尽力发送绑定会话的旧页 Retire 摘除消息。
- **路径与身份实时复核**：装载 `AuthPlugin` 或 `AuthorizationPlugin` 时自动注入 `NavigationAuthorizer`，站内跳转、重挂、事件、查询与上传均按页面路径实时复查登录要求与 GET 查看权限；跨节点转发到达归属节点（owner）后，再次按本机 `AuthGuards` 核对会话记录有效性（无记录的纯 JWT guard 由 Fabric PSK Noise 网格准入保障）。
- **页面 CSP 与客户端 IP**：页面响应默认写入 `livecell.content_security_policy`（`REQUIRED_CSP`），`build` 期拦截封死脚本/样式或放行 `'unsafe-inline'`/`'unsafe-eval'` 脚本的危险策略；准入限流与登录限流统一读取 `SecurityPlugin` 按 `security.trusted_proxy` 还原的 `ClientIp`。
- **多语言协商**：通过 `with_messages(&MESSAGES)` 合并应用与内置文案，或用 `with_catalog` 替换完整目录，与 `I18nPlugin` 共用 `i18n.default_locale`、`i18n.supported` 及 `RequestLanguage` 提取器；首屏按 `kxed_locale` cookie -> `Accept-Language` 协商，并通过 `POST {endpoint}/locale` 切换语言。
- **调用框架能力**：`LivecellAppCtx::call` 将后台 Task、Event、Resident 等调用错误按 `CallFailure` 分类映射为页面 `LiveError`（`into_live_error`）或 Fly `ResourceError`（`into_resource_error`，见 [页面动作调用 kxed 能力](../../livecell/docs/LIVECELL.md#页面动作调用-kxed-能力)）。

## 调用 procedure

`LivecellPlugin::start` 自动为运行时注入 `ProcedureRunner`。组件在 `MountCtx`、`EventCtx` 与 `QueryCtx` 中引入 `LiveProcedures` 后，可直接写 `ctx.call(rename_note, input).await?`（SDUI 的 `ActionSet` 与 Fly 的 `ResourceAction::run` 共用同一通道，不支持流式 procedure）：

- **单次会话核对**：每次组件回调向认证存储核对一次 `IdentityResolution` 并在本次回调的 Policy、导航与 procedure 调用间复用；无会话记录的纯 JWT 凭据在启用认证存储时直接按 `Forbidden` 拒绝，存储故障返回 503 `Unavailable`（`authentication_unavailable`）。
- **表单字符串自动转型**：调用前按目标 procedure 的输入 JSON Schema，将浏览器提交的字符串自动转为整数、浮点数、布尔值（`true/yes/on/1` 与 `false/no/off/0`）、`null` 或 JSON 数组。
- **类型与校验违例合并**：转型失败生成 `type` 规则违例，与 `garde` 校验违例合并为同一次 422 响应，并经 `sdui_field_path` 统一映射为点分字段路径写入 `LiveError.fields`；`FormState::validate` 即时校验仅展示用户已触碰字段的错误。
- **直传文件令牌互通**：开启 `with_object_store_uploads()` 时同步发布 `Arc<dyn UploadService>`，`upload.begin` 在 `<prefix>/_rpc/` 下签发受 `livecell.uploads.direct_max_bytes` 约束的直传 PUT 地址，与页面 `UploadRef` 共用同一套绑定租户的签名密钥。

## 对象存储上传边界

多实例（`N>1`）部署下，`UploadHandler` 必须写入全集群共享存储并声明 `.locality(UploadLocality::Shared)`（声明 `ProcessLocal` 在集群启动时直接报错，运行期入网则置 `kxed_livecell_upload_store_degraded = 1`）。启用 `object-store` feature 后，`LivecellPlugin::with_object_store_uploads()` 复用 [`ObjectStorePlugin`](OBJECT-STORE.md) 的 S3 连接：

- **对象路径与令牌密钥**：文件以 `PutMode::Create` 写入 `<prefix>/<page>/<snowflake-id>-<清洗后文件名>`；返回的令牌格式为 `<对象 key>/<MAC>`，密钥默认从 `app.key` 派生（可用 `livecell.uploads.token_key` 与 `previous_token_keys` 独立管理）并绑定上传者租户。
- **超时清理与镜像回滚**：存储超时或 5xx 返回带 `Retry-After` 的 503，并由托管任务 `livecell-upload-late-write` 回收迟到落盘的对象（见 [部署硬约束](../../livecell/docs/LIVECELL.md#84-部署硬约束)）；启用 `mirror_to` 且镜像写入失败时立即删除主存储对象并返回 500。
- **浏览器直传**：`FileUpload::direct()` 通过 `/_livecell/upload/direct` 与 `/direct/complete` 先签发 `<prefix>/_staging/` 暂存 PUT 地址，上传完成后复制到正式路径并校验大小与魔数类型（详见 [直传对象存储](../../livecell/docs/LIVECELL.md#直传对象存储)）。

## Fly 账户接线

启用 `livecell-fly-seaorm` 后，`FlyAccountPlugin::seaorm(base, home, tables)` 返回组合插件 `FlyDatabaseAccountPlugin`，接好 `SessionPlugin`、`AuthPlugin` 与 `SeaOrmAccountService`。自定义 `AccountService` 用 `FlyAccountPlugin::database`，自定义认证存储用 `FlyAccountPlugin::new`。

当不同租户需要不同的登录首页时，可在账户插件或数据库组合插件上调用 `.with_tenant_login_home("ops", "/t/ops/users")?`。若原 `home` 为 `/t/{tenant}/orders`，`ops` 租户登录、切换到该租户或从账户页返回时，默认进入用户页。有效的站内返回地址优先。指定的固定路径须在站内，并在 `{tenant}` 对应位置写明同一租户。其他租户仍用原模板。登录首页配置不授予页面权限。

- **路由与权限**：`base` 为账户路由前缀（挂载的 11 条账户路由及 `with_registration()` 开启的注册路由自动标为匿名放行；若启用 `AuthorizationPlugin`，需在 `authorization.public_paths` 放行该前缀），`home` 为登录后跳转地址（支持 `{tenant}` 参数）。返回的 `FlyAccounts` 同时实现 `PanelAccess` 与 `GuardAccess`，可直接交给 `Panel::new`。
- **内置运维命令**：自动向应用二进制注入 `fly tenant create`、`fly user create/show/list/password/disable/enable/delete`、`fly member add/update/remove/show` 与 `fly totp import/reset/rekey` 共 15 条子命令（无终端执行破坏性子命令须传 `--force`，支持 `--id <ID>` 精确定位冲突用户名，详见 [账户运维命令](../../livecell/docs/FLY.md#账户运维命令) 与 [参考实现](../../livecell/docs/FLY.md#参考实现-seaormaccountservice)）。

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
