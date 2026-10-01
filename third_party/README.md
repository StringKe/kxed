# third_party

根 `Cargo.toml` 的 `[patch.crates-io]` 引用这里的上游 crate 副本。副本保持上游发布包原样，只在标注 `kxed patch` 的位置修改；`cargo xtask code-shape` 不审计本目录。

## fred 10.1.0

副本来自 crates.io 发布包 `fred-10.1.0`，修改在 `src/modules/inner.rs` 的 `send_command` 与 `src/utils.rs` 的 `basic_request_response`、`request_response`。

### Backpressure 计数泄漏

**上游缺陷。** command channel 满时，fred 给调用方回 `Backpressure`，但 `send_command` 返回 `Ok`，于是调用方在发送前加上的 `cmd_buffer_len` 不会回退。计数泄漏后，router 认为后面还有排队命令，只把单条命令写进写缓冲而不 flush。命令要等累计到 200 条或 8KiB 才会发出，低流量连接上的命令会一直等到 command timeout。重连不会重置这个计数。

**补丁。** 回 `Backpressure` 的分支同时回退计数，tokio 与 glommio 两个实现都改。

**回归测试。** `plugins/redis/tests/lifecycle/backpressure.rs`，在原版 fred 下 FAIL。

### 调用方放弃的命令在重连后照常写出

**上游缺陷。** 命令只在 fred 自己的 command timeout 到期时置位 `timed_out`，`write_command` 与 `retry_buffer` 据此跳过已放弃的命令。调用方用外层 `timeout` 或 `select!` 丢弃请求 future 时不经过这条路径，断线期间排在队列里的命令在重连后照常执行，调用方却早已按失败处理。

**补丁。** 请求 future 持有一个 drop guard，future 被丢弃或结束时置位 `timed_out`，尚未写出的命令因此不再写出。已经写进 socket 的命令不受影响。

**回归测试。** `capabilities/task/tests/storage_redis/late_writes.rs` 的 `admissions_abandoned_while_redis_is_down_are_not_written_after_reconnect`，在原版 fred 下 FAIL。

**删除条件。** 上游发布包含同一修复的版本后，删除副本、`[patch.crates-io]` 条目与 `exclude`，并把依赖升级到该版本。两处修复分别核对，只修了一处时保留副本与另一处补丁。
