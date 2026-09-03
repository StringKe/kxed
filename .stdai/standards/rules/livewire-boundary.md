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

`kxed-livewire` 是可独立依赖的 server-rendered UI engine，不依赖 facade 或 Fabric。组件树不直接执行 SQL，写操作在 handler 中经 service 完成。

page 状态在持有进程内存中；facade 注入 Pinned tag 转发与 store 快照重挂。N>1 部署下 UploadHandler 必须写全集群可读共享存储。

样式使用普通 CSS 文件、语义 class 或组件内 `style!`，禁止 Tailwind CSS、utility CSS framework 和 PostCSS。

唯一 runtime 入口是 `browser/index.ts`，产出 `assets/runtime.js`、source map 与 `assets/api.d.ts`，没有第二套 bundle；Alpine 与 Morph 用仓库内 vendor IIFE，不进 npm dependency；在 `plugins/livewire` 下用 `vp run bundle`、`vp check`、`vp test`。

详见 `livewire` reference。
