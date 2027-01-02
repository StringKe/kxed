---
paths:
  - "**/*.rs"
  - "**/*.ts"
  - "**/*.js"
  - "**/*.sh"
  - "**/*.toml"
  - "**/*.yaml"
  - "**/*.yml"
  - "**/*.json"
  - "**/Dockerfile"
  - "**/Caddyfile"
description: 代码拆分原则与注释语言约束（机械上限由 cargo xtask code-shape 强制）
---
行数上限（样式文件 `.css` 不设）、注释块上限、`<module>/mod.rs` 布局、`#[path]`、命名、Livecell CSS token/图标、跨边界 `RequestContext` 派生、插件 `BackendKind` 别名与 `KEYS *`、`cfg(kxed_loom)`、`clippy::large_futures` 禁静默绕过（阈值 8 KB 见根 `clippy.toml`）及禁 Python/Ruby 脚手架均由 `cargo xtask code-shape` 强制校验。

- 超限实现按真实职责拆分为有语义的 module，禁止编号文件分片。
- 注释与 rustdoc 用简体中文解释原因，保留术语、命令和 API 原名。修改历史写进变更记录，长说明归入相邻的 Markdown。命名、允许的例外及对应检查见[命名规范](../../docs/maintainers/NAMING.md)。拆分文件时用[仓库布局](../../docs/maintainers/LAYOUT.md)核对职责与目录。
