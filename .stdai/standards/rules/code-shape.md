---
type: rules
name: code-shape
description: 单文件 350 行、连续注释块 3 行的形状门禁，以及注释语言与拆分方式
priority: high
applyTo:
  - "**/*.rs"
  - "**/*.ts"
  - "**/*.js"
  - "**/*.sh"
  - "**/*.toml"
  - "**/*.yaml"
  - "**/*.yml"
  - "**/*.json"
  - "**/Dockerfile"
  - "**/Makefile"
  - "**/Caddyfile"
---

每个代码文件最多 350 个物理行，每个连续注释块最多 3 行。`cargo xtask code-shape` 扫描 Git 已跟踪和未忽略的代码文件，覆盖源码与 Cargo、YAML、JSON、Dockerfile 等可执行配置；Markdown、lockfile 和生成目录不计入。

超限实现按真实职责拆成有语义的 module，禁止编号文件分片。

注释与 rustdoc 用简体中文只写 WHY，不记录修改历史，术语、命令和 API 名保持英文；协议、状态机和容量的长说明写入相邻 Markdown。
