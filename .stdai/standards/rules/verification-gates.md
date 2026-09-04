---
type: rules
name: verification-gates
description: kxed 门禁顺序、依赖 advisory 成立条件和证据词汇
priority: high
---

任何代码或可执行配置改动前至少运行 `cargo test --locked -p xtask` 和 `cargo xtask code-shape`。

## 完整门禁

顺序同 `CONTRIBUTING.md`，首个失败处停止并报告：

```bash
cargo fmt --all -- --check
cargo test --locked -p xtask
cargo xtask code-shape
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo test --locked --workspace --all-targets --all-features
RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --all-features --no-deps
cargo check --locked -p kxed-example-hello -p kxed-example-full-backend -p kxed-example-custom-tcp-framer -p kxed-example-plugin-lifecycle -p kxed-example-livewire-cluster
cd plugins/livewire/engine && vp check && vp test && vp run bundle && git diff --exit-code assets/
cargo test --locked -p kxed-example-plugin-stack
cargo xtask default-process-smoke
cargo xtask livewire-cluster-smoke
cargo xtask package
deploy/compose/validate.sh
tests/deploy/static.sh
```

## 依赖 advisory

```bash
test -z "$(cargo tree --workspace --all-features --target all -i rkyv@0.7.46)"
cargo audit --file Cargo.lock --ignore RUSTSEC-2026-0235
```

`RUSTSEC-2026-0235` 的 ignore 仅在前命证明无 active path 时成立；进入 active path 标 `FAIL` 并整改，移出 `Cargo.lock` 时删除 ignore。

`smartstring 1.0.1` 的 `RUSTSEC-2026-0249` 是 unmaintained warning，只跟踪不 ignore；其他漏洞一律 `FAIL`。

## 额外触发

部署变化跑 `deploy-verify` skill；性能或 Fabric 变化跑 `bench-gate` skill。

## 证据词汇

`PASS` 已测通过，`FAIL` 失败，`SKIP` 不适用，`UNKNOWN` 无法验证。部分失败分别报告，不混写全绿。
