---
paths:
  - "crates/**"
  - "capabilities/**"
  - "plugins/**"
  - "**/Cargo.toml"
description: crates 与 plugins 之间允许的 Cargo 依赖方向
---
```text
kxed-macros <- kxed-core
kxed-core <- kxed-fabric
kxed-core <- kxed-task/kxed-procedure
kxed-core + kxed-fabric <- kxed-event/kxed-presence/kxed-resident
kxed-macros <- kxed-procedure/kxed-task/kxed-event/kxed-resident
capability crates + kxed-core <- kxed
kxed-core <- official and third-party plugins
kxed-core + kxed-i18n <- kxed-plugin-i18n
kxed-i18n <- kxed-livecell
kxed-core + kxed-procedure <- kxed-plugin-rpc-ts/kxed-plugin-rpc-java/kxed-plugin-rpc-php/kxed-plugin-rpc-grpc/kxed-plugin-rpc-mcp
kxed + kxed-core + kxed-procedure <- desktop/kxed-tauri
official plugins <- optional facade features
```

- `kxed-core` 拥有 handler context `AppCtx`、HTTP 错误域 `AppErr` 与 WebSocket 合同 `Ws`/`WsFrame`/`WsRoutes`/`ConnectionSink`，不依赖 facade transport 实现、Fabric 或 integration plugin（axum/tower 仅为 pipeline 与 handler 合同）；它只依赖 `kxed-macros`，以再导出 derive `ConfigSection`，第三方 plugin 因此不必直接依赖 macros。
- 第三方 plugin 只依赖 `kxed-core` 就能同时注册 HTTP 路由（`http_transform` 加 `merge_main`）与 `Fn(Ws)` WebSocket handler，写入面实现由 host runtime 提供。
- `kxed-fabric` 不依赖 `kxed-task`、Event、Presence、Resident、facade；`kxed-task` 是 Task 语义的唯一 owner。
- `kxed-task` 不依赖 `kxed-fabric`。Task 的 Fabric 接线经 `kxed-core` SPI（`crates/runtime/src/task/host/routing.rs` 的 `TaskRouteAdapter`）由 facade 私有 assembly 反向注入（`crates/kxed/src/assembly/task_adapter/`、`crates/kxed/src/assembly/cron_placement/`）。
- 官方 plugin 至多依赖 `kxed-core`、`kxed-procedure`、成熟生态库、官方 plugin 前向依赖与自带的 proc-macro 子 crate（如 `plugins/seaorm/macros`），不反向依赖 `kxed` 或 `kxed-fabric`；`kxed-livecell` 是不依赖 `kxed-core` 的独立 SDUI framework，同样不反向依赖 facade 或 Fabric。`kxed-i18n`（`plugins/i18n/catalog`）是不依赖任何 workspace 成员的 Fluent 目录与语言协商 crate，`kxed-livecell` 只依赖它，`kxed-plugin-i18n` 依赖 `kxed-core` 与 `kxed-i18n`。
- `kxed` 只做默认 assembly 与 re-export，不复制能力实现；facade feature 只选择依赖，不绕过 lifecycle。
- `kxed-core` 与 `kxed-procedure` 的 `procedure-host` feature 只给宿主 adapter 用，能启用它的是 `kxed`、`kxed-procedure`、`kxed-plugin-rpc-grpc`、`kxed-plugin-rpc-mcp`、`kxed-plugin-livecell`、`kxed-plugin-auth` 与 `desktop/kxed-tauri`；facade 不转发这个 feature。它放出的 `Caller` 构造入口能绕过 procedure 流水线，规则由 `cargo xtask manifest-check` 核对。

完整所有权表见 `docs/LAYOUT.md`。
