---
type: rules
name: verification-gates
description: kxed 门禁顺序、依赖 advisory 成立条件和证据词汇
priority: high
---

任何代码或可执行配置改动前至少运行 `cargo test --locked -p xtask` 和 `cargo xtask code-shape`。

## 完整门禁

```bash
cargo xtask gate
```

一条命令按顺序跑完全部 18 步，首个失败处停止，逐步打印 `PASS`/`FAIL` 与耗时。修好之后用 `cargo xtask gate --from <step>` 从失败那一步续跑，禁止从头重跑整条；`--only <step>` 只跑一步，`--list` 打印步骤名。

等价的展开顺序，与 `CONTRIBUTING.md` 一致：

```bash
cargo fmt --all -- --check
cargo test --locked -p xtask
cargo xtask code-shape
CARGO_TARGET_DIR=target/all-features cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
CARGO_TARGET_DIR=target/all-features cargo test --locked --workspace --all-targets --all-features
CARGO_TARGET_DIR=target/all-features RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --all-features --no-deps
cargo check --locked -p kxed-example-hello -p kxed-example-full-backend -p kxed-example-custom-tcp-framer -p kxed-example-plugin-lifecycle -p kxed-example-livecell-cluster -p kxed-example-livecell-custom-field -p kxed-example-livecell-foundation
cargo test --locked -p kxed-example-plugin-stack
cargo xtask default-process-smoke
cargo xtask livecell-cluster-smoke
cargo xtask task-cluster-smoke
cargo xtask package
cd plugins/livecell/engine && vp check && vp test && vp run bundle && git diff --exit-code assets/
deploy/compose/validate.sh
tests/deploy/static.sh
```

`--all-features` 三条用独立的 `CARGO_TARGET_DIR`。workspace 的 all-features 组合与 example、smoke 用的 default features 组合 fingerprint 不同，共用一个 target 目录会让两组互相失效缓存，每次切换都全量重编整条依赖链。分开之后两套缓存并存，重复跑门禁只编译真正改动的部分。

example check、`plugin-stack` 测试、三个 smoke 与 `package` 都用 default features，必须连续执行，中间不插入 all-features 命令。

## 依赖 advisory

```bash
test -z "$(cargo tree --workspace --all-features --target all -i rkyv@0.7.46)"
cargo audit --file Cargo.lock --ignore RUSTSEC-2026-0235
```

`RUSTSEC-2026-0235` 的 ignore 仅在前命证明无 active path 时成立；进入 active path 标 `FAIL` 并整改，移出 `Cargo.lock` 时删除 ignore。

`smartstring 1.0.1` 的 `RUSTSEC-2026-0249` 是 unmaintained warning，只跟踪不 ignore；其他漏洞一律 `FAIL`。

## 额外触发

部署变化跑 `deploy-verify` skill；性能或 Fabric 变化跑 `bench-gate` skill。

Task 持久化变化还要分别使用专用 PostgreSQL 和 MySQL 测试库，设置 `KXED_TEST_TASK_DATABASE_URL` 后运行 `CARGO_TARGET_DIR=target/all-features cargo test --locked -p kxed-task --all-features --lib --test storage_sql`。workspace 门禁默认只覆盖 SQLite。CI 的 `task-storage` job 执行这两种后端；缺少可用数据源时相应验证标 `UNKNOWN`。

## 证据词汇

`PASS` 已测通过，`FAIL` 失败，`SKIP` 不适用，`UNKNOWN` 无法验证。部分失败分别报告，不混写全绿。

## 诊断与构建耗时

失败诊断用 `CARGO_TARGET_DIR=target/all-features cargo nextest run --locked --workspace --all-targets --all-features --no-fail-fast` 一次拿到全部失败清单，修复后从失败步骤续跑门禁。诊断与门禁使用相同的 target 和 feature 选择，并共用 all-features 构建缓存。

`cargo nextest` 用于失败诊断，不能替代完整门禁。比较覆盖时按测试清单计数，不累加测试子进程重复输出的结果。nextest 和 `cargo test --all-targets` 都不执行 doctest；验证 rustdoc 示例时单独运行 `CARGO_TARGET_DIR=target/all-features cargo test --locked --workspace --all-features --doc`。命令语义见 [Cargo test](https://doc.rust-lang.org/cargo/commands/cargo-test.html) 和 [Nextest](https://nexte.st/)。

不要为了加速删 `target/`。`cargo clean` 与删除 target 目录换来的是几十分钟全量重编，不是加速。

根 `Cargo.toml` 的 `[profile.dev]` 把工作区 debug info 降到 `line-tables-only`，`[profile.dev.package."*"]` 关掉依赖的 debug info，单个测试二进制从 126 MB 降到 114 MB。改这两项会强制一次全量重编，平时不要动。

门禁里最贵的是 `--all-features` 的 clippy、test、doc 与七个 example check。**同一轮工作里它们只跑一次**：谁负责接线谁只跑 `cargo check`，完整门禁归最后一个环节独家，中间不要提前跑一遍再被后续改动作废。失败后用 `cargo xtask gate --from <step>` 续跑。
