---
type: rules
name: verification-gates
description: kxed 门禁顺序、依赖 advisory 成立条件和证据词汇
priority: high
---

代码或可执行配置改动后、完成声明前至少运行 `cargo test --locked -p xtask` 和 `cargo xtask code-shape`。

## 执行门禁

- 完整入口是 `cargo xtask gate`，18 步顺序及命令由 `CONTRIBUTING.md` 的「本地门禁」维护。
- 首个失败处停止。修复后用 `cargo xtask gate --from <step>` 续跑，禁止从头重跑。`--only <step>` 运行单步，`--list` 查看步骤名。
- all-features 的 clippy、test、doc 使用 `CARGO_TARGET_DIR=target/all-features`。default features 的 examples、plugin-stack、三个 smoke 与 package 连续运行，不穿插 all-features 命令。
- 同一轮工作中，昂贵的完整 clippy、test、doc 和 example check 由最终接线环节统一运行一次。中间修改按需运行局部 check 与行为测试，避免提前执行后因后续修改失效。
- 失败诊断可运行 `CARGO_TARGET_DIR=target/all-features cargo nextest run --locked --workspace --all-targets --all-features --no-fail-fast`。它不替代 gate；nextest 与 `cargo test --all-targets` 均不跑 doctest，需另用 `CARGO_TARGET_DIR=target/all-features cargo test --locked --workspace --all-features --doc` 验证 rustdoc 示例。
- 不删除 `target/`、不运行 `cargo clean`，不修改 debug profile 来加速一轮验证；这些动作会触发全量重编。

## 额外触发

部署变化使用 `deploy-verify` skill；性能或 Fabric 变化使用 `bench-gate` skill。

Task 持久化变化还要分别使用专用 PostgreSQL 和 MySQL 测试库。设置 `KXED_TEST_TASK_DATABASE_URL` 后运行 `CARGO_TARGET_DIR=target/all-features cargo test --locked -p kxed-task --all-features --lib --test storage_sql`。workspace 默认只覆盖 SQLite，缺少后端时该项记 UNKNOWN。

Redis/Valkey 适配器变化还要分别运行两个专用后端。设置 `KXED_TEST_TASK_REDIS_URL` 与 `KXED_TEST_TASK_REDIS_CONTAINER` 后运行 `cargo test --locked -p kxed-task --features storage-redis --test storage_redis -- --include-ignored --test-threads=1`。容器需使用 AOF `always` 和 `noeviction`；套件包含服务器重启，只允许使用本轮创建的专用容器。

## 依赖 advisory

`RUSTSEC-2026-0235` 的 ignore 只在 all-features、all-target 的依赖图中 `rkyv@0.7.46` 没有 active path 时成立。进入 active path 必须整改；移出 Cargo.lock 时删除 ignore。`smartstring 1.0.1` 的 `RUSTSEC-2026-0249` 是 unmaintained warning，只跟踪不 ignore。其他漏洞一律 FAIL。命令与依据见 `SECURITY.md` 和 `CONTRIBUTING.md`。

## 证据

PASS 表示已测通过，FAIL 表示已测失败，SKIP 表示不适用，UNKNOWN 表示缺少验证。部分失败分别报告，不混写全绿。性能与历史运行结果保存在 `docs/verification/`，预算和阈值保存在 `docs/BENCH.md`；历史结果不能证明当前 HEAD。
