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
kxed-core + kxed-fabric <- kxed-task / kxed-event / kxed-presence
capability crates + kxed-core <- kxed
kxed-core <- official and third-party plugins
official plugins <- optional kxed facade features
```

- `kxed-core` 不依赖 facade、协议实现、Fabric 或 integration plugin。
- `kxed-fabric` 不依赖 `kxed-task`、Event、Presence 或 facade。
- `kxed-task` 是 Task 执行语义的唯一 owner。
- 官方 `kxed-plugin-*` 和 `kxed-livewire` 依赖 `kxed-core` 与成熟生态库，绝不反向依赖 `kxed`；反向依赖会形成 Cargo cycle。
- `kxed` 只做默认 assembly 和 re-export，不复制能力 crate 的实现。facade feature 只选择依赖，不绕过 lifecycle，不隐式创建外部连接。

完整所有权表见 `docs/LAYOUT.md`。
