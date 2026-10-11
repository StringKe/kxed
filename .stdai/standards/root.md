# kxed

kxed 是 Rust backend framework：在一份代码里写 HTTP、WebSocket、业务 TCP、业务 UDP、Task、Cron、Event 和 Resident，构建一个 binary，用同一套 API 运行一个或多个进程。`N=1` 是普通 backend 进程，`N>1` 只增加执行面，不改变 handler、业务类型或应用结构。`NodeId`、membership、mesh、`tell`、`ask` 和 HRW 放置属于框架内部 Fabric，不进入 `kxed::prelude`；steal 是保留 wire kind，没有生产者，HRW 放置没有全局选主。

kxed 不是通用 CLI 框架、代码生成器、持久消息系统或服务网格；编译出的应用 binary 自带运维命令（`./app task dead list`），写法见 `docs/guide/09-commands.md`。

## 结构

- `crates/`：契约内核与 facade，均不实现 Plugin，含 `kxed-core`、`kxed-fabric`、`kxed-macros`、facade `kxed` 与 smoke。
- `capabilities/`：默认 assembly 无条件注册的 capability Plugin，含 task、event、presence、resident。
- `plugins/`：optional facade feature 选入的官方集成，含 SDUI framework `kxed-livecell`。
- `examples/`：普通 consumer。
- `benchmark/`：唯一性能、容量与多进程资产。
- `deploy/`：compose、ec2、k8s、observability，同一 full-backend image。
- `tests/`：runtime 进程验证、deploy 镜像与静态验证、repo 打包门禁。
- `tools/xtask/`：全 Rust 自动化，入口 `cargo xtask`。
- `docs/`：教程、合同、设计与验收规范，总索引和文档职责见 `docs/README.md`。

## 关键约束

- Rust 固定 `1.98.1`（`rust-toolchain.toml`）。所有 cargo 命令带 `--locked`，根 `Cargo.lock` 是唯一依赖锁。例外是 `fuzz/`：它是 nightly 独立 workspace（`fuzz/rust-toolchain.toml` 固定 `nightly-2026-10-01`，`cargo fuzz` 没有 `--locked`），`fuzz/Cargo.lock` 由 `cargo xtask fuzz lock` 从根锁派生，共有包的版本与来源必须与根锁一致，由 gate 的 `fuzz-check` 校验，它同时在这个 nightly 上编译检查 fuzz workspace。
- 完成声明必须有当前运行证据。无法执行的检查标记 `UNKNOWN`，静态阅读不能写成 `PASS`。
- 行为变化时同步相关合同、教程和示例。README 只承担用途与入口，设计解释机制与取舍，验收记录按 revision 独立保存；不写工作流水账，不在多处复制同一细节。
- 仓库自动化只用 Rust `xtask`，不引入 Python 或 Ruby 脚手架。
- 依赖选择优先成熟通用库。标准库或生态已有稳定实现的功能不自行实现；判断依据是维护状态、传递依赖规模与是否已在锁文件，不是依赖数量。
- 不发布到 crates.io、不打版本 tag；应用经 git 依赖加根 README 的 `[patch.crates-io]` 使用。仓库不带 GitHub Actions 与 dependabot 配置，收尾与定时验证在本机由 `cargo xtask verify-all` 执行。不支持 Windows。认证只做用户名、密码与可选 TOTP，邮件与 OIDC 不做。
- 破坏性变化写进 `CHANGELOG.md` 的 Unreleased，每条链接 `docs/UPGRADING.md` 的对应小节；`docs/en/` 的 README、MODEL 与 `guide/` 分篇教程随中文版同步。

## Done means

```bash
cargo test --locked -p xtask
cargo xtask code-shape
```

完整门禁见 `verification-gates` rule。AI 配置源在 `.stdai/standards/`，只启用 `claude-code` 和 `codex`。不编辑带 stdagent marker 的文件；改源后运行 `stdagent sync --strict`、`stdagent status`、`stdagent budget --rendered`。
