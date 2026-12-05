---
paths:
  - "crates/**"
  - "**/Cargo.toml"
description: crates 之间允许的 Cargo 依赖方向（与 manifest_check/direction.rs 一致）
---
```text
kxed-duration (Layer 0)
kxed-i18n (Layer 0)
kxed-duration <- kxed-utils
kxed-duration + kxed-utils <- kxed-macros
kxed-macros + kxed-duration + kxed-utils <- kxed-core
kxed-i18n + kxed-utils <- kxed-livecell
kxed-core + kxed-macros + kxed-duration + kxed-utils <- kxed-runtime
kxed-core + kxed-macros + kxed-duration + kxed-i18n + kxed-utils + kxed-livecell + kxed-runtime <- kxed-plugins
crates/* (kxed-plugins/kxed-livecell optional) <- kxed
kxed + kxed-core + kxed-runtime <- desktop/kxed-tauri
```

- `kxed-core` 拥有 handler context `AppCtx`、HTTP 错误域 `AppErr` 与 WebSocket 合同 `Ws`/`WsFrame`/`WsRoutes`/`ConnectionSink`，不依赖 facade transport 实现、runtime Fabric 或插件实现；它只依赖 `kxed-macros`、`kxed-duration` 与 `kxed-utils`，再导出 derive `ConfigSection`。
- 第三方 plugin 只依赖 `kxed-core` 就能同时注册 HTTP 路由与 `Fn(Ws)` WebSocket handler，写入面实现由 host runtime 提供。
- `kxed-runtime` 聚合 `fabric`/`procedure`/`task`/`event`/`presence`/`resident` 子域，内部 Task 的 Fabric 接线仍经 `kxed-core` SPI（`crates/runtime/src/task/host/routing.rs` 的 `TaskRouteAdapter`）由 facade 私有 assembly 反向注入（`crates/kxed/src/assembly/task_adapter/`、`crates/kxed/src/assembly/cron_placement/`）。
- `kxed-plugins` 聚合官方插件（按 feature 隔离），不反向依赖 `kxed`；`kxed-livecell` 是不依赖 `kxed-core` 的独立 SDUI/Fly 框架，只依赖 `kxed-i18n` 与 `kxed-utils`，不反向依赖 facade 或 runtime。
- `kxed` 只做默认 assembly 与 re-export，不复制能力实现；`kxed-plugins` 与 `kxed-livecell` 只能经可选 feature 引入，不进入默认依赖树。
- `kxed-runtime` 的 `procedure-host` feature 只给宿主 adapter 用，允许启用它的 package 为 `kxed`、`kxed-runtime`、`kxed-plugins` 与 `kxed-tauri`；facade 不转发这个 feature，规则由 `cargo xtask manifest-check` 核对。

完整所有权表见 `docs/LAYOUT.md`。
