# third_party

根 `Cargo.toml` 的 `[patch.crates-io]` 引用这里的上游 crate 副本。副本保持上游发布包原样，只在标注 `kxed patch` 的位置修改；`cargo xtask code-shape` 不审计本目录。

## fred 10.1.0

副本来自 crates.io 发布包 `fred-10.1.0`，修改只在 `src/modules/inner.rs` 的 `send_command`。

**上游缺陷。** command channel 满时，fred 给调用方回 `Backpressure`，但 `send_command` 返回 `Ok`，于是调用方在发送前加上的 `cmd_buffer_len` 不会回退。计数泄漏后，router 认为后面还有排队命令，只把单条命令写进写缓冲而不 flush。命令要等累计到 200 条或 8KiB 才会发出，低流量连接上的命令会一直等到 command timeout。重连不会重置这个计数。

**补丁。** 回 `Backpressure` 的分支同时回退计数，tokio 与 glommio 两个实现都改。

**回归测试。** `plugins/redis/tests/lifecycle/backpressure.rs`，在原版 fred 下 FAIL。

**删除条件。** 上游发布包含同一修复的版本后，删除副本、`[patch.crates-io]` 条目与 `exclude`，并把依赖升级到该版本。
