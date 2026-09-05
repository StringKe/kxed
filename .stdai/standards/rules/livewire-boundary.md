---
type: rules
name: livewire-boundary
description: kxed-livewire 的依赖边界、多进程边界、样式禁令和 browser runtime 工具链
priority: high
applyTo:
  - "plugins/livewire/**"
  - "examples/livewire-foundation/**"
  - "examples/livewire-cluster/**"
  - "crates/kxed/tests/livewire*.rs"
---

`kxed-livewire` 与 `kxed-livewire-sdui` 组成 Server-Driven UI (SDUI) framework：UI 结构、内容和行为由服务端 Rust 定义，浏览器只做 morph 与事件回传。两者都不依赖 facade 或 Fabric。

分层是 `kxed-livewire` <- `kxed-livewire-sdui`。runtime 层拥有 component lifecycle、类型化 HTML 构建、wire protocol、字段值存储与 browser runtime，不认识任何字段或布局类型；schema 层拥有 `Schema`、字段、布局、动作与 `ElementKind` 主题槽位。facade feature `livewire` 选 runtime，`livewire-sdui` 隐含 `livewire` 并追加 schema 层。组件树不直接执行 SQL，写操作在 handler 中经 service 完成。

page 状态在持有进程内存中；facade 注入 Pinned tag 转发与 store 快照重挂。N>1 部署下 UploadHandler 必须写全集群可读共享存储。

样式使用普通 CSS 文件、语义 class 或组件内 `style!`，禁止 Tailwind CSS、utility CSS framework 和 PostCSS。

browser runtime 属于 `kxed-livewire`。唯一入口是 `engine/browser/index.ts`，产出 `assets/runtime.js` 与 source map 两件，没有第二套 bundle 也不发布类型声明；接入点是页面里的 `window.$kxed`，第三方用普通脚本注册插件；Alpine 与 Morph 必须按 Morph -> Alpine core -> runtime 的顺序以仓库内 vendor IIFE 加载，不进 bundle，其他 browser 依赖按成熟度和维护状态选择；在 `plugins/livewire/engine` 下用 `vp run bundle`、`vp check`、`vp test`。

详见 `livewire` reference。
