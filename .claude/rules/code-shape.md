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
行数上限、注释块上限、`<module>/mod.rs` 布局、`#[path]`、命名、Livecell CSS token/图标、跨边界 `RequestContext` 派生、插件 `BackendKind` 别名与 `KEYS *`、`cfg(kxed_loom)` 及禁 Python/Ruby 脚手架均由 `cargo xtask code-shape` 强制校验。

- 超限实现按真实职责拆分为有语义的 module，禁止编号文件分片。
- 注释与 rustdoc 用简体中文只写 WHY，不记修改历史，术语、命令与 API 名保持英文；长说明入相邻 Markdown。
