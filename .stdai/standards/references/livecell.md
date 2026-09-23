---
type: references
name: livecell
description: kxed-livecell 与 kxed 的所有权分工、编辑器与资产边界、Panel 与 Resource 契约、多进程边界、wire protocol 行为和容量上限
applyTo:
  - "plugins/livecell/**"
  - "examples/livecell-foundation/**"
  - "examples/livecell-cluster/**"
---

## 所有权

engine 拥有 page 与 component registry、`mount -> event -> render -> drop` 生命周期、component 与 URL 与 validation state、HTML rendering 与 escaping 与 stable DOM identity 与 morph、Layout 与标准 CSS 与 Alpine.js 与 browser runtime 资产、event 与 navigation 与 redirect 与 notification 与 realtime wire protocol、CSRF 与 revision 与 event 去重与 payload validation 与 private topic policy、connection 与 subscription recovery。

engine 另外拥有资产三层解析、`Document` 的具名 slot 与 `<body>` 属性、深色模式首屏属性、页面文案载体 `PageChrome` 与 `ViewerProfile` SPI。

sdui 拥有 `Schema` 与字段、布局、动作、表格、只读详情、仪表盘、通知、面板骨架与导航、页面外壳、表单状态、账户表单和 `ElementKind` 主题槽位。独立 crate `kxed-livecell-fly` 依赖 SDUI，拥有 Resource 契约、CRUD 页面、路由与 service 调用；不在 SDUI 内保留相同应用逻辑。

kxed 拥有 listener 与 HTTP/WebSocket transport 与 request pipeline、plugin start/ready/drain/shutdown/health 与 managed task、`RequestContext` 与 `Identity` 与 Session 与 Authentication 与 Authorization、connection admission 与 outbound bounds 与 Presence 与 topic 与 push 与 broadcast、runtime shutdown 与 metrics 与 typed configuration repository。

## 编辑器字段

`RichText`（Trix）、`CodeEditor`（Prism）与 `MarkdownEditor`（服务端渲染预览）的字段值都是纯字符串，走与其他字段相同的 field store、校验与提交面。浏览器库 vendor 在 `sdui/assets/vendor/`，由字段自己的 `script!(file:)` 按需挂载，不进 `runtime.js`；Prism 的 core 必挂且排在 language component 之前。

三条安全边界：Trix 产出的 HTML 只写进 hidden input 的 `value` 属性，框架不提供把它当 trusted HTML 回写页面的方法；Markdown 丢弃全部原始 HTML，链接与图片只放行 `http`、`https`、`mailto` 与相对路径；代码高亮是客户端行为，首屏 `<code>` 是转义后的纯文本，浏览器只写 `textContent`。

`RichText` 的回传靠向 hidden input 派发冒泡 `input` 事件；自定义事件需要转换成 model 支持的原生事件。`RichText` 不要配 `.live()`，morph 会重建 `<trix-editor>` 的内容；Trix 附件上传不在合同内。

## 资产三层

按 local path > binary 解析。`livecell.assets.local_dir` 用本地目录覆盖内嵌资产，`publish_dir` 把当前生效内容导出成 `<hash>/<public path>`，`base_url` 改写 `<link>` 与 `<script>` 前缀；三个键都用空串表示未设置。

hash 按实际生效的内容算，换了本地文件 URL 就变，`immutable` 缓存头因此仍然安全。三步都在启动时执行一次，改了本地文件要重启进程。本地覆盖目录必须全集群一致，否则各节点算出的 hash 不同，浏览器被切到新节点后拿到 404。

`base_url` 只改写 Layout 自己注册并导出的资产，组件带进来的动态资产继续走保留的 `/_livecell/assets/` fallback 路由。导出用同目录临时文件加 `rename`，旧 hash 目录不清理。只有已注册资产的 logical path 参与磁盘拼接，逐段拒绝 `..` 这类分量，命中不安全路径时拒绝整次操作；浏览器请求路径从头到尾不参与拼接。

## Panel 与 Resource

`PanelLayout` 渲染 sidebar、topbar、content 三段。导航必须在 `mount` 里 `Navigation::resolve(&access, &viewer, path).await` 算出 `ResolvedNavigation`，`render` 同步只读它；裁权入口 `NavigationAccess` 与 engine 侧的 `NavigationAuthorizer` 应接到同一个 authz 服务。

Fly 的 `ResourceContract` 声明 `routes`、`table(state)`、`table_defaults`、`form`、`infolist`、`validator`、`dehydrator`、`record_value`、`record_id`、`access` 与 `records`/`find`/`create`/`update`/`delete`，`ListPage`、`CreatePage`、`EditPage`、`ViewPage` 据此组装，页面之间只用 URL 跳转。表单、表格与显示投影都显式声明。

`actions()` 声明 Page、Record、Bulk 三种 `ResourceAction`，外观与 modal 复用 SDUI。`authorize_action` 默认拒绝，执行前重新授权；批量逐条检查后才调用 `run_action`。列表只接受当前页记录，详情和编辑绑定路由 ID；批量拒绝重复、空集合、超限和失效选择。modal 独立恢复、校验和脱水，业务错误保留输入；service 仍负责事务、幂等和写入时的归属条件。新建、编辑的动作成功后重新装载当前页，放弃未保存表单。

`RelationPages` 注册父记录下的四种 CRUD 页面，每次 mount 从路由解析父 ID 并构造绑定父记录的 Resource，生成的地址保留所有父路径参数。factory 只构造 service，不替代操作授权；service 必须检查父、子记录权限，并在查询、总数和写入中加入父归属条件。父 ID 不取自表单，重挂仍执行相同的授权与恢复流程。

`ResourceContract::mount_form(viewer, reason, form)` 在授权后拿到可信 `Viewer` 与 `MountReason`。只有 `Initial` 是业务首次进入，占号、写草稿、发通知这类一次性副作用不能在 `Navigate` 与 `Remount` 下重做。

路径授权使用 `Identity::tenant()` 作为 casbin domain。Fly 的 `access` 每次 mount、event 与列表取数重新检查资源和记录权限，默认拒绝；内置动作禁用后也拒绝直接调用。数据操作接收可信 `Viewer`，service 必须在每条查询、总数与写入中带租户条件，不能从浏览器字段推断身份。租户路由使用路径段。

Fly 可选 `seaorm` 模块提供 `SeaOrmStore`、`DataScope`、`ColumnRule` 与 `RecordKey`。连接由调用方提供，scope resolver 每次操作重算可信条件，实际更新和删除语句保留 scope。表单与显示投影显式声明，不序列化完整模型到页面。facade 使用 `livecell-fly-seaorm` 加 `seaorm-*` 驱动 feature，独立 crate 使用 `seaorm-postgres`、`seaorm-mysql` 或 `seaorm-sqlite`。

`SeaOrmStore::has_many` 提供一对多关联的列表、CRUD、关联与解除。完整父主键与外键显式映射，操作在同一数据库事务中检查两端 scope；外键来自服务端归属，不接受客户端覆盖。解除只清空可空外键，保留固定 tenant，业务操作权限仍由 service 检查。

表格默认页码分页，`TableQuery::cursor_pagination` 选择双向游标；数据源必须用 `RecordPage::with_cursors` 返回对应模式。MemoryRecords 与 SeaORM 支持排序键加完整唯一键的边界，SeaORM 游标不执行 COUNT 或 OFFSET，关联列表保留全部 scope。游标不是授权凭证，不提供加密或跨请求快照；非法、超长或查询不匹配的 token 必须拒绝。URL 保留游标模式，筛选与排序变化清空边界。

中间表的 `HasMany::many_to_many` 构造 `ManyToMany`，检查父、目标与 pivot 三方 scope，支持 CRUD、attach/detach 和 pivot 更新。中间表两组完整外键建立唯一约束，目标与 pivot 的组合写入使用同一事务。列表通过 SQL join 返回，`pivot.<column>` 查询沿用中间表列权限。detach 保留目标，删除共享目标的权限由 service 显式检查。

认证是用户名加密码加可选 TOTP。RFC 6238 的计算属于 auth plugin，不进组件树。不做邮件，因此密码重置、邮箱验证、更换邮箱与邮件 MFA 都不实现。

## browser runtime 产物

一次 `vp pack` 从 `engine/browser/index.ts` 只产出 `assets/runtime.js` 与 source map。不生成 `api.d.ts`，pack 不设 `globalName`，`package.json` 保持 `private` 且没有 `files`、`types`、`exports`。`vite.config.ts` 的 pack 不能设 `clean`：`assets/` 同时放仓库内 vendor IIFE 与主题 CSS，清空会删掉它们。这条合同由 `browser/tests/build-config.test.mjs` 读配置对象的实际取值钉住。

Alpine magic 是 `$kxed`、`$get`、`$set` 与 `$theme`。`$get`/`$set` 读写 field store 且不发请求；`$theme` 改深色模式档位并写 localStorage，变化以 `kxed:theme.changed` window 事件广播。深色模式属性名是 `data-kxed-theme`，存储键是 `kxed-theme`，写入的是 `system`/`light`/`dark` 偏好值本身。

## 多进程

engine 纯内存保持 page 状态，不直接依赖 Fabric。facade 通过 Pinned tag（按 `(NodeId, generation)` 编码，占 page token 前 16 hex）实现 HTTP/WebSocket 跨节点透明代理转发，浏览器不需要 sticky session。owner 退出后接入节点返回带 `event_id` 的 remount 信号，浏览器带 store 快照与 DOM 脏值在新节点重挂，重挂在 `resume_ttl` 内按 `(旧 page token, event_id)` 幂等回放。

pinned tag 是固定 context 的 blake3 派生值，没有完整性绑定：伪造 token 只能得到 owner 侧 `PageNotFound` 或接入节点本地建页，并受转发准入闸与 `max_pages` 约束。

转发准入闸对 HTTP 转发、WebSocket 中继与 `POST /_livecell/upload` 统一生效：并发闸失败直接 503，按来源限流用定长 4096 桶的令牌桶。限流 key 默认不采信 `X-Forwarded-For`，取请求自带的 page 或 session token；设 `livecell.forward.trusted_proxy = forwarded_headers` 才取该 header 首段。WebSocket 代理按本机通道号取 key，超速是背压等待而不是断连。

字段可以用 `.sensitive()` 标记为敏感、用 `.restorable()` 撤销；`TextInput::password()` 默认敏感，值不进 store 快照，重挂后为空。

N>1 部署下 UploadHandler 必须写入全集群可访问的共享存储（如对象存储或共享卷）；集群节点数与 maxSurge 之和必须小于 32；托管 Livecell 的进程必须具有 PUBLIC_CONNECTIONS 能力。与官方 `SecurityPlugin` 同时装载时，CSP 必须放行 script、style 与 connect，`security.body_limit_bytes` 不得低于 Livecell 的 `max_upload_bytes`，否则启动期 fail-closed。

## 产品层求值

`Closure<T>` 属于 schema 求值内核，静态量和 `Fn(&ClosureCtx<'_>) -> T` 是同一种字段值，render 时才求值。`Section`、`Fieldset` 和 `Grid` 通过 `.schema(...)` 组合字段、布局和操作。

`LiveComponent::schema_state()` 提供结构化 schema 状态，默认 `Value::Null`。通过 `RenderContext::render(...)` 求值时，`ClosureCtx` 暴露当前字段的 `name()`、字符串 `state()`、validation error、`viewer()` 和 `operation()`；`get(path)` 读取直接 key、点分 object path 和数组下标。`RenderOperation` 区分 `Mount`、`Event` 和脱离 runtime 的 `Direct`。

Button 的 `arguments`/`metadata` 进入 wire `calls[].params`/`metadata`，不拼入 action 名称。

`LiveBinding` 声明 input/change/focus/blur/Enter 的服务端字段更新，input 默认 debounce 150 ms，其他触发默认立即更新。throttle 首次发送并在窗口末尾发送最新值。`on(DomEvent, EventAction)` 提供独立原生事件动作、结构化参数和控件值参数，HTML 与 SDUI 共用；不执行表达式。同事件字段更新与动作合批，输入法组合期间不发送中间输入，换页与清理后取消旧计时器。

## Render 与 effect

event 默认 render 权威 page root。`EventContext::morph(target, html)` 在默认 page render 之外追加 region morph，`patch(target, html)` 登记 region morph 并关闭默认 page render，`skip_render()` 只关闭自动 page render，`render_page()` 重新启用。validation error、显式 `Effect::Validation` 或 handler error 始终覆盖 partial/skip 选择，移除非 notification 的 partial morph，并 render 当前真实 page state。

`Html` 携带 markup 与去重后的 assets，动态 assets 在 morph 前安装；直接传递 `Effect` 的 `push`/`broadcast` 不携带 `Html` asset metadata。

普通 morph 失败会 reject command 并派发 `livecell:error`，不自动刷新页面；只有通过同源和无 hash 校验的 `navigate` effect 才允许 navigation-specific 整页恢复。session notification 只对通知产生时已打开的 page 可见。

## Request mode 与 upload

`$kxed.request.get()` 查询 `GET /_livecell` capability，`query(...)` 使用只读 QUERY，`post(...)` 强制 HTTP mutation，`websocket(...)` 强制已连接的 WebSocket mutation；`call/update/batch` 默认优先 WebSocket，连接不可用时以同一 event id 和 wire message 走 POST。四种 mode 共用同一 response decoder 和 effect pipeline。

`FileUpload` 通过 `POST /_livecell/upload` 发送原始 bytes，`UploadHandler` 决定存储和业务校验。

## 上限

server 默认：64 KiB request、128 operations、12 MiB response、8 MiB 单段 HTML、128 returns、128 assets、256 effects、256 dispatches、512 WebSocket chunks。

browser response decoder：16 MiB 总量、8 MiB HTML、JSON depth 32、node 65,536。

kxed adapter 以每 chunk 24 KiB 计算 WebSocket capacity，默认 512 chunks 对应 12 MiB。

`livecell.recovery.max_store_bytes` 与 `livecell.forward.max_pending_uploads` 在 plugin start 期注入 engine，分别约束 store 快照体积与待提交上传票据数。超出 browser protocol 上限或包含零容量的配置在启动前返回错误。
