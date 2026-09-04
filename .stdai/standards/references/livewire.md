---
type: references
name: livewire
description: kxed-livewire 与 kxed 的所有权分工、多进程边界、wire protocol 行为和容量上限
applyTo:
  - "plugins/livewire/**"
  - "examples/livewire-foundation/**"
  - "examples/livewire-cluster/**"
---

## 所有权

engine 拥有 page 与 component registry、`mount -> event -> render -> drop` 生命周期、component 与 URL 与 validation state、HTML rendering 与 escaping 与 stable DOM identity 与 morph、Layout 与标准 CSS 与 Alpine.js 与 browser runtime 资产、event 与 navigation 与 redirect 与 notification 与 realtime wire protocol、CSRF 与 revision 与 event 去重与 payload validation 与 private topic policy、connection 与 subscription recovery。

kxed 拥有 listener 与 HTTP/WebSocket transport 与 request pipeline、plugin start/ready/drain/shutdown/health 与 managed task、`RequestContext` 与 `Identity` 与 Session 与 Authentication 与 Authorization、connection admission 与 outbound bounds 与 Presence 与 topic 与 push 与 broadcast、runtime shutdown 与 metrics 与 typed configuration repository。

## 多进程

engine 纯内存保持 page 状态，不直接依赖 Fabric。facade 通过 Pinned tag（按 `(NodeId, generation)` 编码，占 page token 前 16 hex）实现 HTTP/WebSocket 跨节点透明代理转发，浏览器不需要 sticky session。owner 退出后接入节点返回带 `event_id` 的 remount 信号，浏览器带 store 快照与 DOM 脏值在新节点重挂，重挂在 `resume_ttl` 内按 `(旧 page token, event_id)` 幂等回放。

pinned tag 是固定 context 的 blake3 派生值，没有完整性绑定：伪造 token 只能得到 owner 侧 `PageNotFound` 或接入节点本地建页，并受转发准入闸与 `max_pages` 约束。

转发准入闸对 HTTP 转发、WebSocket 中继与 `POST /_livewire/upload` 统一生效：并发闸失败直接 503，按来源限流用定长 4096 桶的令牌桶。限流 key 默认不采信 `X-Forwarded-For`，取请求自带的 page 或 session token；设 `livewire.forward.trusted_proxy = forwarded_headers` 才取该 header 首段。WebSocket 代理按本机通道号取 key，超速是背压等待而不是断连。

字段可以用 `.sensitive()` 标记为敏感、用 `.restorable()` 撤销；`TextInput::password()` 默认敏感，值不进 store 快照，重挂后为空。

N>1 部署下 UploadHandler 必须写入全集群可访问的共享存储（如对象存储或共享卷）；集群节点数与 maxSurge 之和必须小于 32；托管 Livewire 的进程必须具有 PUBLIC_CONNECTIONS 能力。与官方 `SecurityPlugin` 同时装载时，CSP 必须放行 script、style 与 connect，`security.body_limit_bytes` 不得低于 Livewire 的 `max_upload_bytes`，否则启动期 fail-closed。

## 产品层求值

`Closure<T>` 属于 schema 求值内核，静态量和 `Fn(&ClosureCtx<'_>) -> T` 是同一种字段值，render 时才求值。`Section`、`Fieldset` 和 `Grid` 通过 `.schema(...)` 组合字段、布局和操作。

`LiveComponent::schema_state()` 提供结构化 schema 状态，默认 `Value::Null`。通过 `RenderContext::render(...)` 求值时，`ClosureCtx` 暴露当前字段的 `name()`、字符串 `state()`、validation error、`viewer()` 和 `operation()`；`get(path)` 读取直接 key、点分 object path 和数组下标。`RenderOperation` 区分 `Mount`、`Event` 和脱离 runtime 的 `Direct`。

Button 的 `arguments`/`metadata` 进入 wire `calls[].params`/`metadata`，不拼入 action 名称。

## Render 与 effect

event 默认 render 权威 page root。`EventContext::morph(target, html)` 在默认 page render 之外追加 region morph，`patch(target, html)` 登记 region morph 并关闭默认 page render，`skip_render()` 只关闭自动 page render，`render_page()` 重新启用。validation error、显式 `Effect::Validation` 或 handler error 始终覆盖 partial/skip 选择，移除非 notification 的 partial morph，并 render 当前真实 page state。

`Html` 携带 markup 与去重后的 assets，动态 assets 在 morph 前安装；直接传递 `Effect` 的 `push`/`broadcast` 不携带 `Html` asset metadata。

普通 morph 失败会 reject command 并派发 `livewire:error`，不自动刷新页面；只有通过同源和无 hash 校验的 `navigate` effect 才允许 navigation-specific 整页恢复。session notification 只对通知产生时已打开的 page 可见。

## Request mode 与 upload

`$kxed.request.get()` 查询 `GET /_livewire` capability，`query(...)` 使用只读 QUERY，`post(...)` 强制 HTTP mutation，`websocket(...)` 强制已连接的 WebSocket mutation；`call/update/batch` 默认优先 WebSocket，连接不可用时以同一 event id 和 wire message 走 POST。四种 mode 共用同一 response decoder 和 effect pipeline。

`FileUpload` 通过 `POST /_livewire/upload` 发送原始 bytes，`UploadHandler` 决定存储和业务校验。

## 上限

server 默认：64 KiB request、128 operations、12 MiB response、8 MiB 单段 HTML、128 returns、128 assets、256 effects、256 dispatches、512 WebSocket chunks。

browser response decoder：16 MiB 总量、8 MiB HTML、JSON depth 32、node 65,536。

kxed adapter 以每 chunk 24 KiB 计算 WebSocket capacity，默认 512 chunks 对应 12 MiB。

`livewire.recovery.max_store_bytes` 与 `livewire.forward.max_pending_uploads` 在 plugin start 期注入 engine，分别约束 store 快照体积与待提交上传票据数。超出 browser protocol 上限或包含零容量的配置在启动前返回错误。
