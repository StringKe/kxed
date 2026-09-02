---
type: references
name: livewire
description: kxed-livewire 与 kxed 的所有权分工、多进程边界、wire protocol 行为和容量上限
applyTo:
  - "plugins/livewire/**"
  - "examples/livewire-foundation/**"
---

## 所有权

engine 拥有 page 与 component registry、`mount -> event -> render -> drop` 生命周期、component 与 URL 与 validation state、HTML rendering 与 escaping 与 stable DOM identity 与 morph、Layout 与标准 CSS 与 Alpine.js 与 browser runtime 资产、event 与 navigation 与 redirect 与 notification 与 realtime wire protocol、CSRF 与 revision 与 event 去重与 payload validation 与 private topic policy、connection 与 subscription recovery。

kxed 拥有 listener 与 HTTP/WebSocket transport 与 request pipeline、plugin start/ready/drain/shutdown/health 与 managed task、`RequestContext` 与 `Identity` 与 Session 与 Authentication 与 Authorization、connection admission 与 outbound bounds 与 Presence 与 topic 与 push 与 broadcast、runtime shutdown 与 metrics 与 typed configuration repository。

## 多进程

engine 只依赖 `serde`、`serde_json`、`tokio` 的 `sync` feature 与 `getrandom`，不依赖 facade `kxed`、`kxed-core`，也不访问 Fabric。page 状态只保存在持有该 page 的进程内存中，page token 是 `getrandom` 生成的不透明随机值，不编码进程或节点；框架不跨进程复制、搬运或转发 page。

Livewire 因此是「N>1 只增加执行面」的例外：多进程部署必须在 load balancer 或反向代理配置 sticky session，把同一浏览器 session 固定到最初建立连接的进程。持有 page 的进程退出或重启后，该 page 状态丢失，客户端重连到其他进程会因 page 不存在而失败，需要重新加载页面在新进程上重新 mount。

目标设计（未落地）：把 `kxed-fabric` 的 Pinned 放置 tag（按 `(NodeId, generation)` 精确匹配、加入节点零扰动）写入 page token，由其他进程转发或要求 remount。当前 `pinned_tag`、`pinned_resolve` 与 `KIND_LIVEWIRE` 没有产品消费者，不得把它们写成已有行为。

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

超出 browser protocol 上限或包含零容量的配置在启动前返回错误。
