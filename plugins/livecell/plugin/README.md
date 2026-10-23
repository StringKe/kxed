# kxed-plugin-livecell

`kxed-plugin-livecell` 把 `kxed-livecell` 的 Server-Driven UI runtime 接进 kxed 进程的 lifecycle、HTTP 面与 WebSocket 面。

```toml
[dependencies]
kxed-core = { git = "https://github.com/StringKe/kxed.git" }
kxed-plugin-livecell = { git = "https://github.com/StringKe/kxed.git" }
```

kxed 还没有发布到 crates.io，依赖写成 git 依赖，写法见[仓库 README 快速开始](../../../README.md#快速开始)。

`kxed::plugins::livecell` 是同一 package 的便利 re-export。`sdui` feature 追加 `kxed-livecell-sdui` 的 re-export，facade 的 `livecell-sdui` feature 选它。`fly` feature 选入独立的 [Fly](../fly/README.md) 应用层及账户 host 接线，facade 的 `livecell-fly` feature 选它。`fly-seaorm` feature 再打开 Auth 与 Session 的 SQL 存储，提供主入口 `FlyAccountPlugin::seaorm`（账户 service 建在 `SeaOrmPlugin` 的库上）与自带 `AccountService` 时用的 `FlyAccountPlugin::database`，facade 的 `livecell-fly-seaorm` feature 选它。Fly 本身不依赖 adapter。`object-store` feature 选入基于 `object_store` 的 S3 兼容上传存储 `ObjectStoreUploads`。

## 接线职责

- `LivecellPlugin`：build 期挂 WebSocket 路由与能力发现 GET，start 期挂 HTTP router、页面清扫任务与转发面，drain 期回收全部远端 attachment 并拒绝新的远端连接。
- 转发与恢复的 `auto`：`livecell.forward.enabled` 不是 `false` 且进程接公开连接时，start 期就建好转发器并登记 owner 侧路由；启动配置声明集群时立即激活，否则在运行期首次观察到集群成员时激活（pinned tag 归址、Relay 扇出、资产预热），`livecell.recovery` 的 `auto` 同时打开。激活前铸造的 page 不带 pinned tag，其他进程按本机 page 判定，找不到时经 recovery 重挂。显式 `true` 且进程不接公开连接时 build 失败；`auto` 下的限额在 build 期按「可能开启」校验。
- 路径裁决：装了 `AuthPlugin` 或 `AuthorizationPlugin` 时注入 `NavigationAuthorizer`。navigate、remount 以及已打开页面上的 event、query 与上传都按页面路径复查 `auth.guard_paths`、`auth.required_paths`/`default_policy` 与 authz 策略（action 按 GET，表示仍可查看该页）；匿名 viewer 进入要求登录的路径时 navigate 改为整页加载，重挂与命令回 forbidden。受限 token 的 abilities 上限同样生效。
- owner 侧复核转发来的已认证 viewer：Render、Connect、Message 与上传授权、提交在执行前按本机 `AuthGuards` 确认 guard、subject、tenant 与认证记录 ID 属于一条有效记录，不符回 Unauthorized，存储故障回 Busy；只接受 JWT 的 guard 没有记录可查，依赖 Fabric 准入保证转发头来自经 PSK Noise 握手的 mesh 成员。
- `livecell.*` typed `ConfigSection`：`LivecellConfig` 及其 `recovery`、`forward`、`assets`、`session_cookie`、`i18n` 与 `content_security_policy` 是默认值、取值范围与 fail-closed 校验的唯一 owner；`livecell.uploads`（`prefix`、`timeout`、`token_key`、`previous_token_keys`）由 `ObjectStoreUploadConfig` 单独校验，S3 连接取自 `object_store.s3.*`。
- 页面 CSP：Livecell router 与 Fly 账户 router 下发 `livecell.content_security_policy`（默认 `REQUIRED_CSP`，含 `form-action 'self'`），只在响应还没有 CSP 时写入，SecurityPlugin 的全站默认不覆盖它。build 期拒绝封死 Livecell 的策略，也拒绝过宽的策略：script 生效值含 `'unsafe-eval'`、`'unsafe-inline'`、`*`、`data:`、`blob:`、`http:`、`https:` 或 host 为 `*` 的来源（如 `https://*`），或缺 `base-uri`、`frame-ancestors`。
- 来源判定：转发准入、本机首屏闸与 Fly 登录来源读 SecurityPlugin 按 `security.trusted_proxy` 写入请求扩展的 `ClientIp`，plugin 没有自己的代理配置，也不自己解析转发头；没有这个扩展时准入依次取 viewer 身份与连接对端，Fly 取连接对端。
- 语言：开了 `sdui` 时缺省装组件库内置的 `en` 与 `zh-CN`，`with_messages(&MESSAGES)` 把应用的 `Builtin` 连同内置文案一起装入；`with_catalog` 整份换成自己的 FTL 目录。目录在 build 期与 `i18n.default_locale`、`i18n.supported`（`kxed-plugin-i18n` 的 `I18nConfig`，与 `I18nPlugin` 同一份清单）一起装入 runtime；handler 参数 `RequestLanguage` 是 `kxed-plugin-i18n` 的同一个类型，没有注册 `I18nPlugin` 时由本 plugin 在 start 时提供它读的 `LanguageSetup`。首屏与重挂按 `kxed_locale` cookie、`Accept-Language` 的顺序协商并写 `<html lang>`；转发时由接入进程协商、owner 按本机集合复核。`POST {endpoint}/locale` 写 cookie，浏览器经 `$kxed.setLocale` 原地重挂或整页重载。
- Relay 入站帧按不可信输入准入，不符的整帧拒绝并计入 `kxed_livecell_relay_total{outcome="rejected"}`，准入条件见 [Livecell 安全合同](../../../docs/LIVECELL.md#9-安全合同)。
- Pinned 归址：page token 前 16 个十六进制字符是铸造进程的归址标签，`Locality` 的 Local / Foreign / Gone / Unsettled 四态判定在本 package 内完成。
- 转发面：HTTP 命令、首屏渲染、上传三段式与 WebSocket 代理会话的单跳投递，含准入闸、按来源令牌桶、大响应分块暂存与拉取。
- Relay 扇出与 session 归址：`ClusterRelay` 传播 push/broadcast，notify 按 session owner 单跳投递。
- 重挂成功后向可见 peer 发送旧 page 与发起方 session 的 Retire 消息，接收方只摘除属于该 session 的 page。投递尽力而为，不构成页面唯一性的屏障。
- `kxed_livecell_*` 指标与它们的零值渲染 `idle_metrics`。
- 可选 `FlyAccountPlugin`：将 Fly 的账户 service 接入 SessionPlugin、HTTP 表单、可信身份和连接撤销检查。
- `LivecellAppCtx::call`：页面动作调用 kxed 能力，失败只把错误码与失败分类写进日志，返回的 `PageCallError` 在页面 `event` 里 `?` 成 `LiveError`（按 `into_live_error`），在 Fly Resource service 里 `?` 成 `ResourceError`（按 `into_resource_error`）。
- `fly` feature 的 `into_resource_error`：把 Task、Event、Resident、push 等 kxed 调用的失败按 `CallFailure` 分类转成 Fly `ResourceError`，结果未知的转成 `Unconfirmed`，见 [页面动作调用 kxed 能力](../../../docs/LIVECELL.md#页面动作调用-kxed-能力)。
- `fly-seaorm` feature 的 `FlyAdmin::delete_user_within`：在应用事务里删账户，错误与 `FlyAdmin` 同一组状态码与 code，见 [Fly 的参考实现](../../../docs/FLY.md#参考实现-seaormaccountservice)。

## 应用与 runtime 边界

- UI 结构、组件 lifecycle、wire protocol 与 browser runtime 属于 `kxed-livecell`；字段、布局与主题槽位属于 `kxed-livecell-sdui`。本 package 只做进程接线。
- 跨进程传输、成员视图与节点标识属于 host。本 package 只声明需要什么，不选择怎么送。
- `UploadHandler` 的存储由应用提供。它与 page 归属无关：N>1 部署下必须写全集群可读的共享存储，否则接入进程与持有进程会看到不同的文件集合。handler 用 `.locality(UploadLocality::Shared)` 声明共享存储；进程已在集群中而声明 `ProcessLocal` 时 start 失败；运行期进入集群而声明不是 `Shared` 时写一条日志（`ProcessLocal` 为 error，`Unspecified` 为 warn）并把 `kxed_livecell_upload_store_degraded` 置为 1。
- `ObjectStoreUploads`（`object-store`）是现成的共享存储 handler：`LivecellPlugin::with_object_store_uploads()` 复用已注册的 [`ObjectStorePlugin`](../../object-store/README.md) 的 S3 连接（`object_store.s3.*`，未注册时启动失败），前缀与超时取 `livecell.uploads.prefix`、`livecell.uploads.timeout`，并把 handler 放进 AppState，handler 用 `ctx.livecell_uploads()?` 取得，也可用 `ObjectStoreUploads::new(store, prefix, UploadTokenKey)` 包装任意 `ObjectStore`。对象 key 为 `<prefix>/<page>/<uuid>-<清洗后的名字>`，以 `PutMode::Create` 写入。
- `ObjectStoreUploads` 的 token 是 `<对象 key>/<MAC>`，MAC 的密钥缺省从 `app.key` 派生、随 `app.previous_keys` 轮换，显式写 `livecell.uploads.token_key` 时只用它（旧值写 `previous_token_keys`），`ObjectStoreUploadConfig::signing_key(&AppConfig)` 给出同一把；MAC 绑定上传者租户；`get(token, viewer)`、`signed_url(token, viewer, ttl)` 与 `accepts(token, viewer)` 只接受本前缀下、为该 viewer 租户签发的 token，`verifier()` 可交给 `FileUpload::verify_token`；`signed_url` 签进 `response-content-disposition=attachment`；存储超时或 5xx 回 503 与 `Retry-After`，超时那次已发出的写入或复制交给 `livecell-upload-late-write` managed task 等结局后按 key 删除，见 [LIVECELL 的部署硬约束](../../../docs/LIVECELL.md#84-部署硬约束)；缺省存储是带 `mirror_to` 的 disk 而镜像写失败时回 500，不让浏览器重发，主存储上刚写的对象（直传回报还有暂存对象）随即删除。
- `FileUpload::direct()` 的直传端点 `/_livecell/upload/direct` 与 `/_livecell/upload/direct/complete` 从 AppState 取 `ObjectStoreUploads`，用它的签名器签暂存前缀 `<prefix>/_staging/` 下的 PUT URL，回报时复制到最终 key，单文件上限取 `livecell.uploads.direct_max_bytes`；不注册 `with_object_store_uploads()` 时也可以 `App::provide` 一个带 `with_signer` 的实例，只给直传用而不替换 `UploadHandler`，这样的实例按缺省 100 MiB 限制单文件。合同见 [LIVECELL 的直传对象存储](../../../docs/LIVECELL.md#直传对象存储)。

## 依赖边界

依赖 `kxed-core`、`kxed-livecell`、成熟生态库与官方 plugin 前向依赖。`security` / `authz` 分别选入对应官方 Plugin。`fly` 选入 Fly、Session 与 Auth 的公共 capability 合同。跨进程传输通过 SPI 注入，不依赖 facade 或 Fabric。

## Fly 账户接线

注册 `FlyAccountPlugin::seaorm(base, home)`（`fly-seaorm` feature）：它返回组合 plugin `FlyDatabaseAccountPlugin`，同时承担 `SessionPlugin` 与带 session 的 `AuthPlugin`，start 时用 `SeaOrmPlugin` 的连接与 `fly.accounts.totp_key` 构造 `SeaOrmAccountService`，认证记录与 session 存进同一个库并建表，再把账户句柄与连接交给 `with_panels(..)` 回调注册 Panel。`base` 是账户路由前缀，`home` 是登录后的站内地址，可包含一个 `{tenant}` 路径参数。`FlyAccounts` 同时实现 `PanelAccess` 与 `GuardAccess`：可以直接传给 Fly `Panel`，账户 guard 的角色缺省就是当前租户的成员角色，`with_access` 与 `guard` 两个 builder 只在 `FlyDatabaseAccountPlugin` 上。

自己实现 `kxed_livecell_fly::account::AccountService` 时以 `FlyAccounts::new(base, home, service)` 构造账户句柄，改注册 `FlyAccountPlugin::database(accounts.clone())`。`AccountService::login` 会收到请求来源 `Option<IpAddr>`，用于按来源限流；它与 handler 的 `ClientIp` 是同一个地址，代理配置只写 `security.trusted_proxy`，见 [SECURITY.md](../../../SECURITY.md)。

认证存储或 session 后端要另选时注册 `FlyAccountPlugin::new(accounts.clone())`，同时注册 `SessionPlugin` 与 `AuthPlugin::new().with_store(store, accounts.clone()).with_sessions()`。AuthPlugin 提供 Authentication stage 和可撤销认证记录，FlyAccountPlugin 注册账户路由，并把它挂载的 9 个账户路由（`with_registration()` 打开自助注册页时再加 `register`，见 [Fly 的自助注册](../../../docs/FLY.md#自助注册)）逐条登记为匿名路径，应用不必再写进 `auth.anonymous_paths`；账户前缀下应用自己挂的路由仍按认证策略要求登录。同时注册 `AuthorizationPlugin` 时 `authorization.public_paths` 要覆盖全部账户路由（写账户前缀或逐条列出），见 [Fly 账户与会话](../../../docs/FLY.md#账户与会话)。账户 cookie 必须为 `HttpOnly`，path 必须为 `/`；本地 HTTP 调试需显式关闭 `Secure`。多实例使用应用选择的共享 AuthStore 和 SessionStore，用户名、密码、TOTP 与成员关系由账户 service 验证，不根据进程数量切换数据源。

注册了 `FlyAccountPlugin` 的应用 binary 带 `fly tenant create`、`fly user create/show/list/password/disable/enable/delete`、`fly member add/update/remove/show` 与 `fly totp import/reset/rekey` 十五条运维命令，写入经 `FlyAccounts::admin()`；密码与 TOTP 密钥在终端上不回显地提示输入，提示之前已到达的输入被丢弃，stdin 不是终端时从它读第一行。`fly user password`、`fly user disable`、`fly user delete`、`fly member remove`、`fly totp import` 与 `fly totp reset` 是破坏性命令，没有终端时要带 `--force`。

`fly user`、`fly member` 与 `fly totp` 指定账户时可以用用户名，也可以用 `fly user list` 给出的 `--id <ID>`；用户名规整迁移报两行冲突时，先 `fly user list` 找到两行的 id，再用 `fly user delete --id <ID>` 删掉要舍弃的一行，要保留 id 时改用 `UPDATE fly_users SET username = '<新名字>' WHERE id = <ID>`，见 [Fly 参考实现](../../../docs/FLY.md#参考实现-seaormaccountservice)。提示读 stdin、写 stderr，不要求进程有控制终端；经 `systemd-run` 这类包装执行时的表现没有在 systemd 主机上实测，登记在 [已知问题](../../../docs/KNOWN-ISSUES.md#deploy-runtime)。应用自己的账户命令用 `ctx.fly_accounts()?.admin()?` 取得 `FlyAdmin`，它的方法直接返回带状态码的 `AppErr`，命令体里用 `?` 就得到同样的状态码与退出码。参数、输入约定与报错见 [账户运维命令](../../../docs/FLY.md#账户运维命令)。

账户 HTTP 路由、session 轮换与撤销、TOTP 责任和配置见 [Fly 账户合同](../../../docs/FLY.md#账户与会话)。SDUI 的账户组件只负责呈现，不建立身份或执行认证。

## 跨进程 SPI

page 状态住在持有它的那个进程内存里。N>1 时接入进程要把浏览器命令单跳转发给持有 page 的进程，这条能力由 `mesh` module 的 SPI 表达，由 host 反向注入：

| item | 合同 |
|---|---|
| `OwnerId` | 进程标识的不透明句柄。plugin 只做相等、哈希与排序，绝不解释它的构成 |
| `PinnedTag` | 8 字节归址标签，唯一指向一个进程的一次 incarnation，编码进 page token 前缀 |
| `LivecellMesh` | 本机标识、存活集合、成员订阅、集群与公开连接资格判定，以及分段 tell/ask |
| `MeshInbound` / `MeshReply` | 入站与应答帧的两段形状：路由头加净荷，容量在构造时 fail-closed |
| `MeshAskError` | 一次 ask 的七种失败，按接入进程真正需要区分的处置分开 |
| `MeshHandlerError` | owner 侧 handler 的失败：脱敏文案或应答超帧 |
| `LocalLivecellMesh` | N=1 实现。远端操作直接失败，不进任何 socket |
| `InstalledLivecellMesh` | host 注入位。N=1 可使用本地实现；集群进程缺少可用 mesh 时 build 失败 |

`MAX_MESH_PAYLOAD` 与 `MAX_MESH_HEADER` 是 plugin 侧的帧上限，`MESH_WIRE_KIND` 是会话流量占用的 wire 编号。plugin 按它们在转发前 fail-closed，host 侧的实现必须用编译期断言把自己的传输上限与编号和它们绑住，并保证承载这个编号的进程能接公开连接、drain 期只拒新建会话、路由头走独立的 header 段。

## host 需要接的四件事

1. 按 `ProcessTopology` 在 plugin build 前注入 `InstalledLivecellMesh`。集群进程不能省略该注入。
2. 把 `MESH_WIRE_KIND` 的入站 ask 路由到 `LivecellInbound::on_ask_parts`，tell 路由到 `LivecellForward::on_socket_tell`，两者都用 `LivecellInbound::owner_id()` 作为 owner。
3. 在 `/metrics` 渲染里调 `LivecellForward::render_metrics`，转发面缺席时调 `idle_metrics`。耗时类计数以秒输出（`*_seconds_total`），每个 family 带 `# HELP`。
4. WebSocket 面的单帧上限不得低于 64 KiB，本地路径按它决定何时分块。

协议、恢复和安全边界见 [Livecell 合同](../../../docs/LIVECELL.md)，默认值和校验范围见 [配置参考](../../../docs/CONFIGURATION.md)。可运行接线见 [集群示例](../../../examples/livecell-cluster/README.md)。
