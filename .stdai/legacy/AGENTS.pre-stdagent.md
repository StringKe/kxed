# kxed repository rules

## 验证

- 仓库固定 Rust `1.98.0`（`rust-toolchain.toml`），所有 cargo 命令带 `--locked`；`Cargo.lock` 是唯一依赖锁。
- `cargo xtask` 是 `.cargo/config.toml` 定义的 alias，子命令有 `code-shape`、`package`、`default-process-smoke`、`protocol-smoke`、`compose-contract`。
- 提交前最低门禁：`cargo test --locked -p xtask` 和 `cargo xtask code-shape`。
- 完整门禁按 `CONTRIBUTING.md` 的顺序执行：fmt -> xtask tests -> code-shape -> clippy `-D warnings` -> workspace tests -> rustdoc -> examples check -> `cargo xtask package` -> process smoke；`.github/workflows/ci.yml` 与此一致。
- 性能或 Fabric hot path 变化必须跑 release 门禁（`cargo build --locked --release -p kxed-bench --bins` 后运行 `kxed-gates` 与 `KXED_N=10 kxed-orchestrator`），只有当前 revision 的原始输出能更新 `docs/BENCH.md`。

## 代码形状

- 每个代码文件最多 350 个物理行；`cargo xtask code-shape` 对 rs/toml/yaml/sh/json 等源文件和 Dockerfile、Makefile 强制执行。
- 每个连续注释块最多 3 行；长说明放入相邻 Markdown 文档。
- 超限实现按职责拆成有语义的 module，不使用数字分片规避门禁。
- 代码注释和 rustdoc 使用简体中文，只解释 WHY；技术术语、命令和 API 名称保持 English。

## 结构与依赖方向

- `crates/` 是 framework capability 与 facade，`plugins/` 是独立发布的官方集成，`examples/` 是普通 consumer，`benchmark/` 是唯一性能资产，`deploy/` 全部运行同一 full-backend image。
- 依赖方向见 `docs/LAYOUT.md`：capability crate 和官方 plugin 不得依赖 `kxed` facade（只依赖 `kxed-core`）；`kxed-core` 不依赖 Fabric；facade 只做默认 assembly 和 re-export。
- 仓库自动化只用 Rust `xtask`，不引入 Python 或 Ruby 测试脚手架。

## 测试与合同

- 测试只通过公开 API、真实进程行为、协议 round-trip、metrics 或退出结果证明合同；禁止读取源码文本、注释或函数拼写来断言实现存在。
- 新增配置必须进 typed `ConfigSection`，并覆盖 source precedence、错误脱敏和 fail-closed 测试；新增 Plugin 必须覆盖 dependency、readiness、task ownership、rollback 和 shutdown。
- 依赖门禁：`rkyv@0.7.46` 禁止出现在 workspace 依赖树；`cargo audit` 仅在 lockfile 无 active dependency path 时 ignore `RUSTSEC-2026-0235`（条件与解除时机见 `SECURITY.md`）。
- 提交使用 Conventional Commits，按可独立验证的逻辑部分增量提交。
