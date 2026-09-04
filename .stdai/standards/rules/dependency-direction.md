---
type: rules
name: dependency-direction
description: crates 与 plugins 之间允许的 Cargo 依赖方向
priority: high
applyTo:
  - "crates/**"
  - "plugins/**"
  - "**/Cargo.toml"
---

```text
kxed-core <- kxed-fabric
kxed-core <- kxed-task
kxed-core + kxed-fabric <- kxed-event/kxed-presence/kxed-resident
kxed-macros <- kxed-task/kxed-event/kxed-resident
capability crates + kxed-core <- kxed
kxed-core <- official and third-party plugins
official plugins <- optional facade features
```

- `kxed-core` 不依赖 facade transport 实现、Fabric 或 integration plugin（axum/tower 仅为 pipeline 合同）。
- `kxed-fabric` 不依赖 `kxed-task`、Event、Presence、Resident、facade；`kxed-task` 是 Task 语义的唯一 owner。
- `kxed-task` 不依赖 `kxed-fabric`。Task 的 Fabric 接线经 `kxed-core` SPI（`capabilities/task/src/adapter.rs` 的 `TaskRouteAdapter`）由 facade 私有 assembly 反向注入（`crates/kxed/src/assembly/task_adapter.rs`、`cron_placement.rs`），给 `capabilities/task/Cargo.toml` 添加 `kxed-fabric` 是被禁止的。
- 官方 plugin 至多依赖 `kxed-core`、成熟生态库与官方 plugin 前向依赖，绝不反向依赖 `kxed` 或 `kxed-fabric`；`kxed-livewire` 是不依赖 `kxed-core` 的独立 SDUI framework，同样不反向依赖 facade 或 Fabric。
- `kxed` 只做默认 assembly 与 re-export，不复制能力实现；facade feature 只选择依赖，不绕过 lifecycle。

完整所有权表见 `docs/LAYOUT.md`。
