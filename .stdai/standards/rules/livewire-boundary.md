---
type: rules
name: livewire-boundary
description: kxed-livewire 的依赖边界、多进程边界、样式禁令和 browser runtime 工具链
priority: high
applyTo:
  - "plugins/livewire/**"
  - "examples/livewire-foundation/**"
  - "crates/kxed/tests/livewire*.rs"
---

`kxed-livewire` 是可独立依赖的 server-rendered UI engine，不依赖 facade `kxed`，也不直接依赖或访问 Fabric。组件树不直接执行 SQL，写操作在 event handler 中经应用 service 完成。

page 状态只在持有它的进程内存中，token 不编码节点；`N>1` 依赖 sticky session，进程退出后客户端重新加载页面。Pinned tag 转发或 remount 是未落地的目标设计，不得写成已有行为。

样式使用普通 CSS 文件、语义 class 或组件内 `style!`，禁止 Tailwind CSS、utility CSS framework 和 PostCSS。

唯一 runtime 入口是 `browser/index.ts`，产出 `assets/runtime.js`、source map 与 `assets/api.d.ts`，没有第二套 bundle；Alpine 与 Morph 用仓库内 vendor IIFE，不进 npm dependency；在 `plugins/livewire` 下用 `vp run bundle`、`vp check`、`vp test`。

详见 `livewire` reference。
