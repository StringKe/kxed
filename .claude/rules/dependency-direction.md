---
paths:
  - "crates/**"
  - "**/Cargo.toml"
description: crates 间依赖方向与所有权边界（机械规则由 cargo xtask manifest-check 强制）
---
[仓库布局](../../docs/maintainers/LAYOUT.md)列出各层的职责和所有权。`cargo xtask manifest-check` 核对 crate 依赖方向、workspace 依赖继承和 `procedure-host` 特性白名单。检查公开入口时对照[主包能力表](../../docs/reference/CAPABILITIES.md)。打包顺序还需考虑构建与开发依赖，见[发布计划](../../docs/maintainers/RELEASING.md#打包依赖顺序)。

- 主包 `kxed` 负责默认装配和公开导出，各能力仍由所属包实现。
- 主包的私有装配代码通过 `kxed-core` 的 SPI 向 `kxed-runtime` 中的 Task 注入 Fabric 接口。
