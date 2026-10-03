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

## sqlx-core 0.9.0

副本来自 crates.io 发布包 `sqlx-core-0.9.0`，修改在 `src/net/tls/tls_rustls.rs` 的 `RustlsSocket::poll_flush` 与 `poll_shutdown`，新增 `poll_write_tls`。

### TLS 连接断开等服务端回包

**上游缺陷。** `poll_flush` 与 `poll_shutdown` 都经 rustls 的 `complete_io`，它在没有待写数据时转去读。`close_hard` 先 flush 再 shutdown，写缓冲为空也会调用 flush，于是一直等到服务端发来数据。调用方放弃的语句仍在服务端执行（MySQL 的行锁等待、长 DML）或连接黑洞时，断开不返回，连接池名额放不出；回池探测、业务池与 auth 探测池的硬关闭都走这条路径。上游 #4251 只改了 `StdSocket::poll_ready`，没有覆盖这里。

**补丁。** flush 只在 rustls 有待写数据时写出 TLS 记录，再 flush 内层 socket；shutdown 写出 close_notify 后直接关闭内层 socket。读取仍由 `poll_read_ready` 驱动 `complete_io`。

**回归测试。** `capabilities/task/src/storage/sql/transaction/settlement_tests.rs` 的 `an_abandoned_finish_frees_its_connection_after_one_continuation_and_one_release_probe`，在原版 sqlx-core 与默认开启 TLS 的 MySQL 上 FAIL（名额约 4.7s 才放出，上限 2.8s）。

**删除条件。** 上游发布包含同一修复的版本后，删除副本、`[patch.crates-io]` 条目与 `exclude`，并把依赖升级到该版本。
