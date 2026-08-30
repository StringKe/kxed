---
type: rules
name: livewire-boundary
description: kxed-livewire 的依赖边界、样式禁令和 browser runtime 工具链
priority: high
applyTo:
  - "plugins/livewire/**"
  - "examples/livewire-foundation/**"
  - "crates/kxed/tests/livewire*.rs"
---

`kxed-livewire` 是可独立依赖的 server-rendered UI engine，不依赖 facade `kxed`，也不直接依赖或访问 Fabric；反向依赖会形成 Cargo cycle。组件树不直接执行 SQL，写操作在 event handler 中经应用 service 完成。

样式使用普通 CSS 文件、语义 class 或组件内 `style!`，禁止 Tailwind CSS、utility CSS framework 和 PostCSS。

唯一 runtime 入口是 `browser/index.ts`，产出 `assets/runtime.js`、source map 和由 `browser/api.ts` 生成的 `assets/api.d.ts`；没有第二套 SDK bundle 或 types tsconfig。Alpine 与 Morph 使用仓库内 vendor IIFE，不打入 npm dependency。在 `plugins/livewire` 下用 `vp run bundle`、`vp check`、`vp test` 构建。

所有权分工、wire protocol 行为和容量上限见 `livewire` reference。
