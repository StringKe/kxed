---
paths:
  - "crates/**"
  - "**/Cargo.toml"
description: crates 间依赖方向与所有权边界（机械规则由 cargo xtask manifest-check 强制）
---
Crate 依赖方向、workspace 依赖继承与 `procedure-host` feature 白名单均由 `cargo xtask manifest-check` 强制校验，完整所有权表见 `docs/maintainers/LAYOUT.md`。

- `kxed` 只做默认 assembly 与 re-export，不复制能力实现。
- `kxed-runtime` 内部 Task 的 Fabric 接线经 `kxed-core` SPI 由 facade 私有 assembly 反向注入。
