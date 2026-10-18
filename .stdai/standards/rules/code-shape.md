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

每个代码文件最多 350 个物理行，每个连续注释块最多 3 行。Rust 的 `///` 与 `//!` 里 fenced 代码块（两行 ``` 之间，含这两行）是可编译示例，不计入 3 行；围栏外的散文仍按同一块累计。`cargo xtask code-shape` 扫描 Git 已跟踪和未忽略的代码文件，覆盖源码与 Cargo、YAML、JSON、Dockerfile 等可执行配置；Markdown、lockfile 和生成目录不计入。`third_party/` 下的上游补丁 crate 与 `*/assets/vendor/` 下逐字节等于上游发布物的浏览器构建也不审计，vendor 校验值记在同目录 README。

超限实现按真实职责拆成有语义的 module，禁止编号文件分片。

具有子模块的 Rust 职责使用 `<module>/mod.rs`，入口与子模块同目录；单文件职责保留 `<module>.rs`。目录按所有权组织，不用 `#[path]` 维持与目录不符的内部模块名；这两条同样由 `cargo xtask code-shape` 核对。完整职责见 `docs/LAYOUT.md`。

Livecell、SDUI 与 Fly 的组件 CSS 只读设计 token：字面高度、字阶之外的字号（含 em 与 px）、阶梯外 rem 间距、4rem 以下的阶梯外宽度与自定义属性尺寸、时长、层级数字、十六进制颜色、自建 `@keyframes` 与数学函数里无单位 token 同长度相加减由 `cargo xtask code-shape` 拒绝，字面量只写在 `plugins/livecell/engine/assets/tokens.css` 与 `motion.css`，规则见 `docs/SDUI.md` 的「设计系统」。

注释与 rustdoc 用简体中文只写 WHY，不记录修改历史，术语、命令和 API 名保持英文；协议、状态机和容量的长说明写入相邻 Markdown。
