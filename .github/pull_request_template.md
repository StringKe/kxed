## Behavior

描述用户可见行为、对应规格和失败语义。

## 受影响合同

- [ ] 已按 `docs/README.md` 的文档职责同步受影响的合同、设计、配置、指南与示例
- [ ] 文档移动后的相对链接、锚点和 `.stdai/standards/` reference 已同步
- [ ] 行为变化不波及任何合同文档

## Evidence

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo test --locked -p xtask`
- [ ] `cargo xtask code-shape`
- [ ] `CARGO_TARGET_DIR=target/all-features cargo clippy --locked --workspace --all-targets --all-features -- -D warnings`
- [ ] `CARGO_TARGET_DIR=target/all-features cargo test --locked --workspace --all-targets --all-features`
- [ ] `CARGO_TARGET_DIR=target/all-features RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --all-features --no-deps`
- [ ] examples compile and relevant protocol behavior is exercised
- [ ] deployment assets pass static and server-side schema validation when affected
- [ ] release benchmarks pass when hot paths, queues, Fabric or scheduling are affected

未执行的项目写明 `UNKNOWN` 和补齐条件。需要留档的运行结果写入 `docs/verification/`，包含 revision、环境和原始输出；验收规范不追加流水账。测试通过不能替代生产网络、controller condition 或云负载均衡器证据。
