---
type: rules
name: verification-gates
description: kxed 门禁顺序、依赖 advisory 成立条件和证据词汇
priority: high
---

所有 cargo 命令带 `--locked`。任何代码或可执行配置改动前至少运行 `cargo test --locked -p xtask` 和 `cargo xtask code-shape`。

## 完整门禁

顺序与 `.github/workflows/ci.yml` 一致，在首个失败处停止并报告：

```bash
cargo fmt --all -- --check
cargo test --locked -p xtask
cargo xtask code-shape
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo test --locked --workspace --all-targets --all-features
RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --all-features --no-deps
cargo check --locked -p kxed-example-hello -p kxed-example-full-backend -p kxed-example-custom-tcp-framer -p kxed-example-plugin-lifecycle
cargo test --locked -p kxed-example-plugin-stack
cargo xtask default-process-smoke
cargo xtask package
deploy/compose/validate.sh
tests/deploy/static.sh
```

## 依赖 advisory

```bash
test -z "$(cargo tree --workspace --all-features --target all -i rkyv@0.7.46)"
cargo audit --file Cargo.lock --ignore RUSTSEC-2026-0235
```

`RUSTSEC-2026-0235` 的 ignore 只在第一条命令证明 all-features、all-targets product graph 没有 active path 时成立。`rkyv 0.7.46` 进入 active path、或从 `Cargo.lock` 消失时，都必须删除 ignore；进入 active path 还要立即标 `FAIL` 并升级、替换或关闭引入它的 feature。

`smartstring 1.0.1`（Casbin -> Rhai）的 `RUSTSEC-2026-0249` 是 unmaintained warning，保留跟踪但不使用 vulnerability ignore，因此安全状态不能表述为 `no advisory`。其他 vulnerability 一律 `FAIL`。

## 额外触发

Docker 或部署资产变化跑 `deploy-verify` skill；性能或 Fabric hot path 变化跑 `bench-gate` skill。

## 证据词汇

`PASS` 已运行且通过，`FAIL` 已运行且失败，`SKIP` 明确不适用，`UNKNOWN` 当前环境无法验证。部分门禁失败时分别报告相关 `PASS` 与无关 `FAIL`，不把整组描述成全绿。
