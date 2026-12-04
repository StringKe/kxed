# kxed

kxed 是 Rust backend framework：在一份代码里写 HTTP、WebSocket、业务 TCP、业务 UDP、Task、Cron、Event 和 Resident，构建一个 binary，用同一套 API 运行一个或多个进程。`N=1` 是普通 backend 进程，`N>1` 只增加执行面，不改变 handler、业务类型或应用结构。`NodeId`、membership、mesh、`tell`、`ask` 和 HRW 放置属于框架内部 Fabric，不进入 `kxed::prelude`；steal 是保留 wire kind，没有生产者，HRW 放置没有全局选主。

kxed 不是通用 CLI 框架、代码生成器、持久消息系统或服务网格；编译出的应用 binary 自带运维命令（`./app task dead list`），写法见 `docs/guide/04-commands.md`。

## 结构

- `crates/`：12-Crate 架构中的 8 个主包与冒烟测试，含 `duration`、`i18n`、`macros`、`core`、`livecell`（引擎/SDUI/Fly）、`runtime`（fabric/procedure/task/event/presence/resident）、`plugins`（39 个官方插件按 feature 隔离）、顶层 facade `kxed` 与 `smoke`。
- `third_party/`：4 个改名直接依赖发布包（`kxed-chitchat`、`kxed-fred`、`kxed-sea-orm`、`kxed-sea-orm-migration`）与 3 个 `[patch.crates-io]` 本地补丁副本。
- `examples/`：普通 consumer。
- `benchmark/`：唯一性能、容量与多进程资产。
- `deploy/`：compose、ec2、k8s、observability，同一 full-backend image。
- `tests/`：runtime 进程验证、deploy 镜像与静态验证、repo 打包门禁。
- `tools/xtask/`：全 Rust 自动化，入口 `cargo xtask`。
- `docs/`：教程、合同、设计与验收规范，总索引和文档职责见 `docs/README.md`。

## 关键约束

- Rust 固定 `1.98.1`（`rust-toolchain.toml`）。所有 cargo 命令带 `--locked`，根 `Cargo.lock` 是唯一依赖锁。例外是 `fuzz/`：它是 nightly 独立 workspace（`fuzz/rust-toolchain.toml` 固定 `nightly-2026-10-01`，`cargo fuzz` 没有 `--locked`），`fuzz/Cargo.lock` 由 `cargo xtask fuzz lock` 从根锁派生，共有包的版本与来源必须与根锁一致，由 gate 的 `fuzz-check` 校验，它同时在这个 nightly 上编译检查 fuzz workspace。
- 完成声明必须有当前运行证据。无法执行的检查标记 `UNKNOWN`，静态阅读不能写成 `PASS`。
- 行为变化时同步相关合同、教程和示例。README 只承担用途与入口，设计解释机制与取舍；不写工作流水账，不在多处复制同一细节。
- 仓库自动化只用 Rust `xtask`，不引入 Python 或 Ruby 脚手架。
- 依赖选择优先成熟通用库。标准库或生态已有稳定实现的功能不自行实现；判断依据是维护状态、传递依赖规模与是否已在锁文件，不是依赖数量。
- 版本与发布体系支持 `0.0.x-alpha` -> `0.0.x-beta` -> `0.0.x` 正式版三档渠道，当前阶段门禁锁定仅向 crates.io 发布 `0.0.x-alpha`（首发 `0.0.1-alpha`），通过 `.github/workflows/ci.yml`（`CI`）执行日常检查、`.github/workflows/publish.yml`（`Publish`）响应 `v0.0.*` tag 执行发版；全量多后端与内核级故障注入收尾验证在本机由 `cargo xtask verify-all` 执行。Windows 保证 `cargo check`（gate 的 `windows-check`），不做运行验证。认证默认提供用户名、密码与可选 TOTP，同时支持按需启用可选的 OAuth/OIDC 登录（`auth-oauth`）。
- 用户可见的行为变化写进 `CHANGELOG.md`。文档只有简体中文版。

## Done means

```bash
cargo test --locked -p xtask
cargo xtask code-shape
```

完整门禁见 `verification-gates` rule。Claude Code 配置直接维护在根 `CLAUDE.md` 与 `.claude/`：`rules/` 保存规则，`skills/` 保存技能，`commands/` 保存命令，`agents/` 保存子代理，`references/` 保存按需阅读的参考入口。

## 规则说明

项目规则维护在 `.claude/rules/`，下列相对路径提供规则入口：

- @.claude/rules/code-shape.md -- 代码形状
- @.claude/rules/dependency-direction.md -- 依赖方向
- @.claude/rules/livecell-boundary.md -- Livecell 应用边界
- @.claude/rules/plugin-storage.md -- 插件存储后端标准
- @.claude/rules/testing-contract.md -- 测试合同
- @.claude/rules/verification-gates.md -- 验证门禁
- @.claude/rules/commit-and-pr.md -- 提交规范
