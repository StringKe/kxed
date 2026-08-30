## Behavior

描述用户可见行为、对应规格和失败语义。

## Evidence

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo test --locked -p xtask`
- [ ] `cargo xtask code-shape`
- [ ] `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings`
- [ ] `cargo test --locked --workspace --all-targets`
- [ ] `RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --no-deps`
- [ ] examples compile and relevant protocol behavior is exercised
- [ ] deployment assets pass static and server-side schema validation when affected
- [ ] release benchmarks pass when hot paths, queues, Fabric or scheduling are affected

未执行的项目写明 `UNKNOWN` 和补齐条件。测试通过不能替代生产网络、controller condition 或云负载均衡器证据。
