# third_party

这里是打过补丁的上游 crate 副本。chitchat、fred、sea-orm 与 sea-orm-migration 改名为 `kxed-chitchat`、`kxed-fred`、`kxed-sea-orm`、`kxed-sea-orm-migration`，`[lib] name` 保持上游名，赋予统一版本号 `0.0.15-alpha` 作为第 0 层包发布至 crates.io，并由根 `Cargo.toml` 的 `[workspace.dependencies]` 引用，`Cargo.toml` 的 `[package.metadata.kxed] upstream` 记录上游名；sqlx-core、sqlx-sqlite 与 object_store 是传递依赖，由仓库根 `Cargo.toml` 的 `[patch.crates-io]` 在本仓库构建与门禁测试中替换。副本取上游发布包的内容，统一删掉打包元数据 `.cargo_vcs_info.json`、`Cargo.toml.orig` 与 `Cargo.lock`（发布包里有哪几件就删哪几件），其余只在标注 `kxed patch` 的位置修改；`cargo xtask code-shape` 不审计本目录。

`src/lib.rs` 与 `rustfmt.toml` 的 `kxed patch`：

| 改动 | 作用 |
|---|---|
| 副本根目录的 `rustfmt.toml`（`disable_all_formatting = true`） | 只在 fred 与 chitchat 副本中（fred 上游原有的 nightly 格式选项已删去）。副本经 path 依赖进入 `cargo fmt --all` 的范围，这个设置让 rustfmt 不改写也不报告上游源码的差异 |
| `#![forbid(unsafe_code)]` | 只在 fred 与 chitchat 副本中；sqlx-core 0.9.0 发布包的 `src/lib.rs` 原本就有这一行，不是补丁。副本不在 workspace 内，不受 workspace 的 `unsafe_code` lint 约束；在 crate 根禁止 unsafe。fred 上游唯一的 unsafe（`utils.rs` 的 `from_inner_unchecked`）换成了 bytes-utils 的安全 const 构造器 |

副本取自的上游 `.crate` 发布包与 crates.io index 记录的 SHA-256 一致。核对时下载同版本发布包，`shasum -a 256` 结果应与下表相同，解包后与副本做 diff，差异只应是上面三件打包元数据、`kxed patch` 标注处，以及许可证正文：chitchat 发布包不带许可证文件，副本补了上游仓库的 MIT `LICENSE`；sqlx-core 发布包里的 `LICENSE-APACHE` 与 `LICENSE-MIT` 只有指向上游仓库根的相对路径（`../LICENSE-APACHE`），副本换成同版本 `sqlx-0.9.0` 发布包里的正文。`docs-check` 要求每个副本至少有一个超过 200 字节的 `LICENSE*` 文件。

| 发布包 | SHA-256 |
| --- | --- |
| `chitchat-0.14.0.crate` | `9d8f2788d4e3bdf065cf949afec8789b8e3b7912b297d2229511341b6e26111a` |
| `fred-10.1.0.crate` | `3a7b2fd0f08b23315c13b6156f971aeedb6f75fb16a29ac1872d2eabccc1490e` |
| `sqlx-sqlite-0.9.0.crate` | `488e99c397a62007e4229aec669a179816339afc6d2620ca6fa420dbee2e982c` |
| `sqlx-core-0.9.0.crate` | `05b44e85bf579a8eeb4ceaa77a3a523baf2bf0e9bac7e40f405d537b5d2d5ccb` |
| `object_store-0.14.2.crate` | `f1796bc93603f78c5760a69f2d58badc9618d22adade0a95385bb2adbae4eb94` |
| `sea-orm-2.0.4.crate` | `40bc08e0aa1963295a30473f98d9b4c9c2b0b3a028381e0143cb2647d0a59a32` |
| `sea-orm-migration-2.0.4.crate` | `07970137dbbed6daf56a2429db349abfb68ed1c79206957c30d4a0e9ea808c08` |

副本是 path 包，`cargo audit` 审计根锁时看不到它们对应的上游版本。gate 的 `advisory` 步因此按副本的上游名与版本另外合成一份 crates.io 来源的锁文件审计，规则见 [SECURITY.md](../SECURITY.md#依赖与-advisory-门禁)。RustSec 对这些上游版本发布 advisory 时门禁 FAIL，处置是升级到上游修复版并删除副本，不加 ignore。

## 补丁表

仓库根 `Cargo.toml` 的 `[patch.crates-io]` 维护下面三项传递依赖补丁，供本仓库门禁测试与官方容器镜像构建使用。外部应用从 crates.io 引入 `kxed` 时无需配置任何补丁即可直接编译运行；若外部应用自身需要在本机复现相同的连接池故障加固或清零上游传递依赖的安全公告，可按需自行参考配置。`kxed-sea-orm` 与 `kxed-sea-orm-migration` 等四个改名包已作为第 0 层直接依赖发往 crates.io，不在下表内。

| crate | 作用范围 | 补丁作用 |
|---|---|---|
| `sqlx-core` | 仓库构建与容器镜像 | 连接回池、TLS 与关池的修复，数据库黑洞场景下及时释放连接池名额并保障有界停机 |
| `sqlx-sqlite` | 仓库构建与容器镜像 | sqlx 固定在 0.9.0 时，SQLite 驱动解析到修复 RUSTSEC-2026-0459 的 `libsqlite3-sys` |
| `object_store` | 仓库构建与容器镜像 | 时间类型换成 `time`，不依赖 chrono 与 humantime（RUSTSEC-2026-0542、RUSTSEC-2026-0543） |

## sqlx-sqlite 0.9.0

副本来自 crates.io 发布包 `sqlx-sqlite-0.9.0`。`Cargo.toml` 的 `kxed patch` 将 `libsqlite3-sys` 从 `>=0.30.1, <0.38.0` 改为 `>=0.39.0, <0.40.0`，以使用修复 [RUSTSEC-2026-0459](https://rustsec.org/advisories/RUSTSEC-2026-0459) 的 SQLite。Rust 源码保持发布包原样。许可证正文与 sqlx-core 副本相同，取自 sqlx 0.9.0 发布包。

上游 [main 的依赖声明](https://github.com/transact-rs/sqlx/blob/main/sqlx-sqlite/Cargo.toml) 已将上界放宽到 `<0.40.0`，但尚无包含该声明的 0.9.1 发布包。副本将下界同时限定在安全版本，避免锁回存在漏洞的较低版本。

删除条件：上游发布可解析 `libsqlite3-sys >=0.39.0` 的驱动后，升级驱动并核对锁文件仍使用安全版本，再删除副本、根与 fuzz 的补丁项，并同步本文件补丁表。验证由 advisory、fuzz-check 与 SQLite 存储测试覆盖。

## chitchat 0.14.0

副本来自 crates.io 发布包 `chitchat-0.14.0`，修改在 `src/listener.rs` 的 `trigger_event`、`src/lib.rs` 的 `MAX_UDP_DATAGRAM_PAYLOAD_SIZE`、`src/message_serialize.rs` 的 `ChitchatEnvelope` 编解码方法、`src/serialize.rs` 的 `deserialize_stream`、`src/digest.rs` 的 `Digest::deserialize_v0` 与 `src/delta.rs` 的 `DeltaSerializer::with_mtu` 及 `DeltaBuilder::apply_op`。

### 多字节字符开头的 key 让 gossip 状态 panic

**上游缺陷。** 每次写入 key，`trigger_event` 都用 `&key[0..1]` 作为监听器前缀范围的下界。key 以多字节 UTF-8 字符开头时，这个切片越过字符边界并 panic。对端 delta 经 `apply_delta` 写入时同样走这条路径，持有集群 PSK 的成员发出这样的 key 会让接收方的 chitchat task panic。

**上游跟踪。** 未提交上游，上游也没有对应 issue 或 PR；2026-11-16 核对时 0.14.0 发布包与上游 main 的 [`chitchat/src/listener.rs`](https://github.com/quickwit-oss/chitchat/blob/main/chitchat/src/listener.rs) 仍用 `&key[0..1]` 取下界。

**补丁。** 下界改为 key 的第一个完整字符。

**回归测试。** `crates/runtime/src/fabric/membership/gossip_values.rs` 的 `a_gossip_key_that_starts_with_a_multibyte_character_is_stored`，在原版 chitchat 下 panic；fuzz 样本在 `fuzz/regressions/fabric_gossip_values/`。

### 公开 `ChitchatEnvelope` 内存编解码、预留 AEAD 开销并限制解压流与极小 MTU

**上游缺陷。** `ChitchatEnvelope::{serialize, deserialize}` 在上游为 `pub(crate)` 且 `MAX_UDP_DATAGRAM_PAYLOAD_SIZE` 硬编码为 `65_507`，外层加密 socket 若不改副本只能借回环明文 UDP 端口中转，且满载报文加上 60 字节 AEAD 头尾后超出 IPv4 UDP 上限（`65_567 > 65_507`）。同时 `deserialize_stream` 无总字节与条目上限地循环解压 zstd 块，单个高压缩比数据报可膨胀至数百 MiB 触发 OOM；当本机摘要占满报文使 `delta_mtu < 100` 时，`DeltaSerializer::with_mtu` 直接触发 `assert!(mtu >= 100)` panic，且 `DeltaBuilder::apply_op` 未拒绝倒退 `max_version` 的操作。

**补丁。** 公开 `ChitchatEnvelope` 内存编解码入口供 `SealedSocket` 原地加解密，将 `MAX_UDP_DATAGRAM_PAYLOAD_SIZE` 设为 `65_507 - 60 = 65_447`；在 `deserialize_stream` 与 `Digest::deserialize_v0` 中限制单包解压后不超过 `256 KiB`、块数不超过 `1024`、条目数不超过 `4096`，并限制 `node_id` 与 `cluster_id` 不超过 `256` 字节；移除 `DeltaSerializer::with_mtu` 的 `assert!(mtu >= 100)` 改为安全钳制分块阈值，并在解码期拒绝倒退 `max_version`。

**回归测试。** `crates/runtime/src/fabric/membership/transport/sealed_tests.rs` 与 `crates/runtime/src/fabric/membership/tests.rs`（覆盖单 socket 内存封包、满载 UDP 上限、zstd 压缩流炸弹拦截与极小 `delta_mtu` 无 panic 应答）。

**删除条件。** 触发源是 crates.io 上 chitchat 出现 0.14.0 之后的版本；逐处对照本节列出的六个模块核对是否含等价修复，满足后按下面的步骤退场，删的是最后一个副本时另见文末「删除最后一个副本」。

1. 删除副本与根 `Cargo.toml` `exclude` 里的对应项。
2. 把 `[workspace.dependencies]` 的 `chitchat` 改回上游 `chitchat` 的该版本（去掉 `package = "kxed-chitchat"` 与 `path`）。
3. 运行 `cargo xtask fuzz lock` 重新派生 `fuzz/Cargo.lock`。
4. 文档不靠手列清单：副本目录删掉后运行 `cargo xtask docs-check`，补丁退场规则（`tools/xtask/src/docs_check/patch_retirement.rs`）逐行报出仍提到 `kxed-chitchat` 或 `third_party/chitchat` 的 Markdown（含[发布流程](../docs/RELEASING.md#上游副本与本地补丁说明)与打包依赖顺序第 0 行），按报告改到清空。
5. 不含这两种写法的副本说明（[SECURITY.md](../SECURITY.md#依赖与-advisory-门禁) 供应链段落、本文件发布包表的对应行与本节）以 `rg -n 'chitchat' -g '*.md' -g '*.toml' -g '*.rs' -g '!third_party/**'` 为准一并删掉，代码注释与 rustdoc 里的副本说明同样要删，历史记录 `CHANGELOG.md` 保留原文。

## fred 10.1.0

副本来自 crates.io 发布包 `fred-10.1.0`，修改在 `src/modules/inner.rs` 的 `send_command`、`src/utils.rs` 的 `basic_request_response`、`request_response`，`src/router/commands.rs` 的 `process_ask`、`process_moved`，以及回复配对涉及的 `src/protocol/types.rs`（`ProtocolFrame::into_resp3_reply`）、`src/protocol/connection.rs`（`Connection::subscribed` 及其读写处）、`src/router/types.rs` 的 `poll_connection`、`src/router/responses.rs` 的 `check_pubsub_message`、`preprocess_frame` 与 `src/router/utils.rs` 的 `process_response`，以及握手读回复的 `src/protocol/connection.rs`（`ExclusiveConnection::request_response`）。

fred 上游的最新发布仍是 2025-02-27 的 v10.1.0，仓库此后没有推送（2026-10-19 核对 [aembke/fred.rs](https://github.com/aembke/fred.rs)）。下面五处只有 Backpressure 一处有他人提交的上游 issue，其余未提交上游，也没有对应 issue 或 PR。

### 握手期间对端关闭被报成协议错误

**上游缺陷。** `ExclusiveConnection::request_response` 读到 EOF 时返回 `Ok(Resp3Frame::Null)`。AUTH 的回复处理把 Null 交给 `frame_into_string`，得到 `Protocol Error: Expected string.`；`fail_fast` 的 client 直接把它当成协议错误失败，不按重连策略重试。没有密码时握手只发 PING，Null 被当成正常回复，连接已经关闭却静默通过。端口代理或正在重启的节点在握手期间关闭连接时就会走到这条路径。

**补丁。** 读到 EOF 时返回 IO 错误 `Connection closed before reply.`，`Display` 为 `IO Error: Connection closed before reply.`，按重连策略处理。RESP 的 null 回复仍以 `Some` 到达，不受影响。

**回归测试。** `crates/plugins/tests/redis/lifecycle/startup.rs` 的 `a_peer_closing_during_authentication_fails_start_as_an_io_error` 与 `a_client_without_fail_fast_reconnects_past_a_handshake_closed_by_the_peer`（FakeRedis，进 gate）：前者断言 `fail_fast` 的启动错误是 IO 错误而不是 `Expected string`，后者断言关闭 `fail_fast` 的 client 越过被关闭的握手后连上。

### Backpressure 计数泄漏

**上游缺陷。** command channel 满时，fred 给调用方回 `Backpressure`，但 `send_command` 返回 `Ok`，于是调用方在发送前加上的 `cmd_buffer_len` 不会回退。计数泄漏后，router 认为后面还有排队命令，只把单条命令写进写缓冲而不 flush。命令要等累计到 200 条或 8KiB 才会发出，低流量连接上的命令会一直等到 command timeout。重连不会重置这个计数。

**上游跟踪。** [aembke/fred.rs#383](https://github.com/aembke/fred.rs/issues/383)（open），描述同一处计数泄漏。

**补丁。** 回 `Backpressure` 的分支同时回退计数，tokio 与 glommio 两个实现都改。

**回归测试。** `crates/plugins/tests/redis/lifecycle/backpressure.rs`，在原版 fred 下 FAIL。

### 调用方放弃的命令在重连后照常写出

**上游缺陷。** 命令只在 fred 自己的 command timeout 到期时置位 `timed_out`，`write_command` 与 `retry_buffer` 据此跳过已放弃的命令。调用方用外层 `timeout` 或 `select!` 丢弃请求 future 时不经过这条路径，断线期间排在队列里的命令在重连后照常执行，调用方却早已按失败处理。

**补丁。** 请求 future 持有一个 drop guard，future 被丢弃或结束时置位 `timed_out`，尚未写出的命令因此不再写出。已经写进 socket 的命令不受影响。

**回归测试。** `crates/runtime/tests/task/storage_redis/late_writes.rs` 的 `admissions_abandoned_while_redis_is_down_are_not_written_after_reconnect`，在原版 fred 下 FAIL。

### cluster 的 ASK 重定向发回源节点

**上游缺陷。** slot 迁移期间，源节点对不在本地的 key 回 `ASK <slot> <目标节点>`。`process_ask` 把 `ASKING` 发到目标节点，但重发的命令只设了 `hasher`，仍按缓存的 slot map 路由回源节点，于是再次收到 `ASK`，循环到 `ASKING` 次数耗尽。耗尽后 `process_ask` 返回错误，router task 随之结束，整个 client 不再重连；调用方看到 `Max attempts reached.`。上游 main 分支的 `process_ask` 与 10.1.0 相同。

**补丁。** `ASKING` 成功后把命令的 `cluster_node` 设为 `ASK` 给出的节点，命令与 `ASKING` 走同一连接；`ASKING` 失败时只让这条命令失败并按重连策略 `defer_reconnection`，不结束 router task。`process_moved` 重发前清掉 `cluster_node`，`ASK` 之后又收到 `MOVED` 的命令按刷新后的 slot map 路由。

**回归测试。** `crates/plugins/tests/redis/topology/cluster/redirect.rs` 的 `ask_and_moved_redirects_follow_a_slot_migration`，由 `cargo xtask services rounds --only redis-cluster` 运行，在原版 fred 下迁移中写新 key 返回 `Max attempts reached.` 而 FAIL。

### 形似 pubsub 帧的数组回复被吞掉，之后的回复全部错位

**上游缺陷。** 每个读到的帧在交给队首命令之前都先过 `check_pubsub_message`。长度 3 到 4、首元素是 `subscribe`、`psubscribe`、`unsubscribe` 等的数组被当成订阅确认丢弃；RESP2 解码时 `into_resp3` 还把首元素是 `message`、`pmessage`、`smessage` 的数组（任意嵌套层）改写成带 `pubsub` 前缀的 push 帧，顶层的这类帧被当成 pubsub 消息转给订阅者。连接从没发过订阅命令时这些数组只可能是普通回复，例如 `LRANGE` 读到内容为 `["message", "news", "hello"]` 的列表、`HGETALL` 读到首个字段名为 `subscribe` 的哈希。被吞掉后队首命令不出队，拿到下一条命令的回复，这条连接此后的每个回复都错后一位；任何帧到达都会清空 unresponsive 计时，所以错位一直持续到连接因别的原因断开。真实 Redis 8.10.1 与 Valkey 9.0.4 上 `LRANGE` 拿到了随后 `GET` 的回复。

**补丁。** `Connection` 记录是否写出过订阅类命令（`CommandKind::is_pubsub`）。没有订阅的连接上，RESP2 帧按结构逐层转换为 RESP3，不加 `pubsub` 前缀；`check_pubsub_message` 只把 push 帧当作带外消息，数组一律交给队首命令。发过订阅命令的 RESP2 连接保持上游判定，此时服务端只允许订阅相关命令与 PING，数组回复本来就是订阅帧。独占连接（握手与 backchannel）从不订阅，按结构转换。

**回归测试。** `crates/plugins/tests/redis/lifecycle/pairing.rs` 的 `array_replies_shaped_like_pubsub_frames_stay_paired_with_their_commands`（FakeRedis，进 gate）与 `crates/plugins/tests/redis/real_server.rs` 的 `list_values_shaped_like_pubsub_frames_keep_replies_paired`（真实服务端，由 `cargo xtask services rounds --only redis` 运行），在原版 fred 下都 FAIL：`LRANGE` 拿到 `GET` 的回复。

**删除条件。** 触发源是 #383 关闭，或 crates.io 上 fred 出现 10.1.0 之后的版本；出现后逐处对照本节列出的函数核对是否含同一修复，只修了一部分时保留副本与其余补丁，全部修了按下面的步骤退场；删的是最后一个副本时另见文末「删除最后一个副本」。

1. 删除副本与根 `Cargo.toml` `exclude` 里的对应项，`tools/xtask/src/services/affected.rs` 的路径前缀常量 `FRED` 与轮次触发表里对它的引用一并删除。
2. 把 `[workspace.dependencies]` 的 `fred` 改回上游 `fred` 的该版本（去掉 `package = "kxed-fred"` 与 `path`）。
3. 运行 `cargo xtask fuzz lock` 重新派生 `fuzz/Cargo.lock`。
4. 副本目录删掉后同样以 `cargo xtask docs-check` 的退场报告为准，逐行改掉仍提到 `kxed-fred` 或 `third_party/fred` 的 Markdown（含发布流程的前提表与第 0 行、Redis plugin README、Task 存储合同），直到报告清空。
5. 不含这两种写法的副本说明（SECURITY.md 供应链段落与 `crates/runtime/docs/REDIS.md` 里 Fred 补丁的散文、本文件发布包表的对应行与本节）以 `rg -n -i 'fred' -g '*.md' -g '*.toml' -g '*.rs' -g '!third_party/**'` 为准一并删掉，历史记录保留原文。

## sqlx-core 0.9.0

副本来自 crates.io 发布包 `sqlx-core-0.9.0`，修改在 `src/net/tls/tls_rustls.rs` 的 `RustlsSocket::poll_flush` 与 `poll_shutdown`（新增 `poll_write_tls`），`src/pool/connection.rs` 的 `return_to_pool` 与两个 `Floating::close_hard`，以及 `src/pool/inner.rs` 的 `connect`（建连与退避随关池放弃、`after_connect` 失败后的关闭）。

### TLS 连接断开等服务端回包

**上游缺陷。** `poll_flush` 与 `poll_shutdown` 都经 rustls 的 `complete_io`，它在没有待写数据时转去读。驱动的 `close` 与 `close_hard` 都经 `shutdown`，先 flush 再关闭，写缓冲为空也会调用 flush，于是一直等到服务端发来数据。调用方放弃的语句仍在服务端执行（MySQL 的行锁等待、长 DML）或连接黑洞时，断开不返回，连接池名额放不出。连接池的硬关闭改为直接丢弃连接（见下一节）后，经这里的是优雅关闭：回池探测判定关闭、超龄与关池时的 `close`。上游 [transact-rs/sqlx#4251](https://github.com/transact-rs/sqlx/pull/4251) 只改了 `StdSocket::poll_ready`，没有覆盖这里。

**上游跟踪。** sqlx 仓库已迁到 transact-rs/sqlx。同一缺陷的报告是 [#4449](https://github.com/transact-rs/sqlx/issues/4449)，修复 PR 是 [#4450](https://github.com/transact-rs/sqlx/pull/4450)（2026-10-19 核对时未合并）。

**补丁。** flush 只在 rustls 有待写数据时写出 TLS 记录，再 flush 内层 socket；shutdown 写出 close_notify 后直接关闭内层 socket。读取仍由 `poll_read_ready` 驱动 `complete_io`。

**回归测试。** `crates/runtime/tests/task/storage_sql/faults/blackholed.rs` 的 `an_idle_connection_reaped_on_a_blackholed_server_frees_the_pool_slot`（维护任务按 `idle_timeout` 回收空闲连接）与 `closing_a_pool_whose_idle_connection_is_blackholed_completes`（关池），由 `cargo xtask services rounds --sql mysql --only task-sql-blackhole` 运行，需要 `kxed-test-netfilter:local` 镜像。两条都是优雅关闭路径：连接空闲在池里时服务端黑洞，关闭必须在 15s 内返回。MySQL 上用例断言连接走 TLS（官方镜像默认开启，sqlx 默认 preferred）并调大会话 `wait_timeout`，避免服务端主动断开让挂在读上的关闭读到 EOF；PostgreSQL 轮次是明文，只证明同一场景不挂起。去掉补丁、改用 crates.io 原版 sqlx-core 0.9.0 后运行同一轮次，这两条用例都 FAIL（空闲连接回收后名额一直放不出，关池超过 15s 仍不返回），带补丁时 4 条全部 PASS（2026-10-22，`359ed484`）。补丁退场时以这两条在原版上转 PASS 为判据。

### 连接池硬关闭等写缓冲写出

**上游缺陷。** 回池探测出错、取出前 ping 失败或 `after_connect` 出错时，连接池调用驱动的 `close_hard`。PostgreSQL 与 MySQL 驱动的 `close_hard` 只做 `stream.shutdown()`，而 `BufferedSocket::shutdown` 先把写缓冲 flush 完。调用方放弃的大语句只写出一部分、对端不再读（主机黑洞、发送缓冲已满）时，flush 一直等可写，直到内核放弃连接，期间连接池名额放不出；TLS 下 `poll_write_tls` 同样等可写。

**上游跟踪。** [#4349](https://github.com/transact-rs/sqlx/issues/4349)（open）报告同一族的名额泄漏；在研的 [#4350](https://github.com/transact-rs/sqlx/pull/4350) 与 [#4407](https://github.com/transact-rs/sqlx/pull/4407) 给回池加期限，不改硬关闭的 flush。

**补丁。** 连接池的三处硬关闭直接丢弃原始连接，不经 shutdown 与 flush，由内核关闭 socket。这些调用点都在连接已判定损坏的分支上，不需要关闭报文；SQLite 驱动的 `close_hard` 本来就是丢弃连接。`close` 的优雅关闭不受影响。

**回归测试。** 见下一节的黑洞用例：它们让发送缓冲在 iptables 黑洞上持续满载，覆盖硬关闭与回池的三个分支。

### 连接回池时三处关闭与多余的 ping 无期限

**上游缺陷。** `return_to_pool` 在三种情况下关闭连接：池已关闭、连接超过最大寿命、`after_release` 探测返回 `false`。这三处都走优雅关闭，先发关闭报文再 flush 写缓冲；探测返回 `true` 时还要再 ping 一次。优雅关闭与这次 ping 都不设期限。调用方放弃的写语句只写出一部分而数据库主机黑洞时，它们一直等到内核放弃 TCP 重传，期间占着一个池名额，默认 4 个名额很快耗尽。

**上游跟踪。** 回池无期限是 [#4349](https://github.com/transact-rs/sqlx/issues/4349)，修复 PR [#4350](https://github.com/transact-rs/sqlx/pull/4350) 与 [#4407](https://github.com/transact-rs/sqlx/pull/4407)；多余的 ping 是 [#4469](https://github.com/transact-rs/sqlx/issues/4469)，PR [#4470](https://github.com/transact-rs/sqlx/pull/4470)。2026-10-19 核对时都未合并。

**补丁。** 三处关闭都改为直接丢弃连接（`close_hard`），由内核关闭 socket；探测通过时先核对 `is_in_transaction()` 与 `should_flush()` 均为假（若连接仍处于未闭合事务或有排队未刷出的报文则直接 `close_hard` 丢弃防跨请求泄漏），确认干净后直接回池，不再追加无期限 ping：探测本身是一次往返，已经排空被放弃语句的回复并证明连接可用；未设 `after_release` 的 `ping` 通过后同样执行该脏状态拦截。

**回归测试。** `crates/runtime/tests/task/storage_sql/faults/blackholed.rs` 的 `an_abandoned_write_on_a_blackholed_connection_frees_the_pool_slot` 与 `an_overage_connection_with_an_abandoned_write_frees_the_pool_slot`，由 `cargo xtask services rounds --only task-sql-blackhole` 在 PostgreSQL 与 MySQL 上运行，需要 `kxed-test-netfilter:local` 镜像。去掉补丁的原版 sqlx-core 在 MySQL 上 2/2 FAIL，PostgreSQL 上本机构造不出写缓冲残留而 2/2 PASS（2026-10-06 本机运行）。

### 关池等 `min_connections` 维护的建连重试跑完

**上游缺陷。** 连接池没有 `idle_timeout` 与 `max_lifetime` 时，`min_connections` 维护以 300 s 期限在后台建连，连接被拒绝时按指数退避重试，退避封顶为期限的五分之一（60 s）。这段重试先占了池的一个 size，循环里只在开头检查一次池是否已关闭。数据库停机时维护进入重试，库恢复之后它仍可能睡在一次长退避里；`close()` 等全部 size 归还，于是要等这次退避与下一次建连结束，业务进程的停机因此在 `database close timed out` 上失败。`db-outage` 的 fly-tenant 格子在 PostgreSQL stop 之后停机时以 1 退出，由此发现。

**上游跟踪。** 未提交上游，上游没有对应 issue 或 PR；[#4455](https://github.com/transact-rs/sqlx/pull/4455) 只给 `PoolInner::close()` 的等待加期限，没有改 `connect` 的建连与退避。

**补丁。** `connect` 的每次建连与每次退避都和关池事件竞争，关池后立即以 `PoolClosed` 放弃，归还占用的 size。建连 future 先 `pin!` 再交给 `CloseEvent::do_until`：按值传入时启动期每个执行建连的 tokio worker 线程栈多驻留约 300 KiB，S20 的空闲内存（`phys_footprint`）因此涨约 1.3 MB。

**回归测试。** `crates/plugins/tests/seaorm/pool_close.rs` 的 `closing_a_pool_abandons_the_min_connections_retry_against_a_refused_server`（进 gate）：`min_connections = 1` 的懒连接池连向拒绝连接的端口，等维护占住 size 后关池，必须在 `EVENT_LIMIT` 内返回。去掉补丁的原版在 2026-10-14 本机运行为 FAIL（等满 `EVENT_LIMIT` 55 s 超时），加上补丁 PASS。

**删除条件。** 触发源是上面各节的上游 issue 关闭或 PR 合并后进入 crates.io 的 sqlx-core 发布版本，没有上游跟踪的一节看 0.9.0 之后的发布版本；逐处核对的规则同 fred 一节。sqlx-core 不是根 `Cargo.toml` 唯一的 `[patch.crates-io]` 条目，sqlx-sqlite 与 object_store 各自独立；补丁表删到空时还要按下一节改 xtask。

1. 代码与配置：删除副本、`[patch.crates-io]` 条目与 `exclude`，并把依赖升级到该版本。`tools/xtask/src/services/affected.rs` 的路径前缀常量 `SQLX` 与轮次触发表里对它的引用一并删除：留下它时编译与 `docs-check` 都通过，受影响轮次表里却多一个永远匹配不到的前缀。xtask 里其余写到副本的位置以 `rg -n 'sqlx-core|sqlx_core' tools/xtask -g '*.rs'` 的输出为准逐处处理。
2. fuzz 锁：`fuzz/Cargo.toml` 沿用根补丁表的 `[patch.crates-io]` 里同样删掉 `sqlx-core` 一项（补丁表里没有其他项时删整张表），再运行 `cargo xtask fuzz lock` 重新派生并提交 `fuzz/Cargo.lock`，否则 fuzz workspace 的 path 补丁指向不存在的目录，gate 的 `fuzz-check` FAIL。
3. 文档同步：改完代码后运行 `cargo xtask docs-check`，按补丁退场规则（`tools/xtask/src/docs_check/patch_retirement.rs`）清空提及该副本路径的行，并将本文件补丁表与[发布流程](../docs/RELEASING.md#上游副本与本地补丁说明)中对应的说明一并删除。

## object_store 0.14.2

副本来自 crates.io 发布包 `object_store-0.14.2`，把时间类型从 chrono 换成 `time`、把时长文本从 humantime 换成内联实现，改动的文件是 `src/lib.rs`（`ObjectMeta` 与 `GetOptions` 的时间字段）、`src/util.rs` 与 `src/client/header.rs`（RFC 2822 解析与 `%Y%m%d` 格式化）、`src/client/mod.rs`（条件请求头）、`src/client/s3.rs`、`src/aws/credential.rs`、`src/gcp/credential.rs`、`src/azure/{credential,client}.rs`、`src/local.rs`、`src/memory.rs`、`src/http/client.rs`、`src/prefix.rs`、`src/integration.rs`（测试）、`src/config.rs`（`parse_duration` 与 `format_duration` 的内联替代）。

**上游缺陷。** chrono 0.4.45 命中 [RUSTSEC-2026-0543](https://rustsec.org/advisories/RUSTSEC-2026-0543)，humantime 2.4.0 命中 [RUSTSEC-2026-0542](https://rustsec.org/advisories/RUSTSEC-2026-0542)，两条都是 unmaintained，没有 patched 版本。两者在 object_store 里都是必选依赖，没有可以关闭的 feature；上游 main 分支（2026-11-18 核对）仍是 `chrono = "0.4.34"` 与 `humantime = "2.1"`，没有可升级的修复版。

**补丁。** 时间类型统一换成 `time::OffsetDateTime`（`ObjectMeta.last_modified`、`GetOptions` 的两处条件时刻、`Prop` 与 `BlobProperties` 的 `last_modified`）；RFC 2822 与 RFC 3339 的解析与格式化改用 `time` 的 `well_known` 格式与 `format_description!`；`ClientConfigKey` 的时长文本改用内联的 `<数字><单位>` 解析与格式化，语法与 `kxed-duration` 一致。

**对 kxed 的影响。** `ObjectMeta.last_modified` 的类型从 `chrono::DateTime<Utc>` 变成 `time::OffsetDateTime`，`ObjectStoreClient` 的签名不变。仓库内读取 `last_modified` 的位置只有 `crates/plugins/src/object_store/store/local_list.rs` 的构造处。

**删除条件。** 触发源是 crates.io 上 object_store 出现 0.14.2 之后的版本且其中不再依赖 chrono 与 humantime。满足后删除副本、根与 fuzz `Cargo.toml` 的补丁项与 `exclude` 里的对应项，运行 `cargo xtask fuzz lock` 重新派生 `fuzz/Cargo.lock`，再按 `cargo xtask docs-check` 的补丁退场报告改掉仍提到 `third_party/object_store` 的 Markdown。

## sea-orm 2.0.4

副本来自 crates.io 发布包 `sea-orm-2.0.4`，只改 manifest 与 arrow 集成相关的源码。`Cargo.toml` 删掉 `[dependencies.chrono]` 段，`default` 去掉 `with-chrono`（`with-chrono` feature 本身保留，只留 sea-query 的对应项），`with-json` 去掉 `chrono?/serde`；同时删掉 `[dependencies.sea-orm-arrow]` 段与 `with-arrow` feature，`docs.rs` 与 `tests-features` 两处 feature 列表一并去掉 `with-arrow`。

**上游缺陷。** `Cargo.toml` 声明的 `chrono` 是必选依赖（feature 只决定是否对外导出类型），即使构建时不启用 `with-chrono`，chrono 也留在 `Cargo.lock` 里；chrono 0.4.45 命中 [RUSTSEC-2026-0543](https://rustsec.org/advisories/RUSTSEC-2026-0543)，unmaintained 且没有 patched 版本。`sea-orm-arrow` 经由 arrow 系列硬依赖 chrono，同样把握手条目带进根锁。

**补丁。** 除 manifest 外删掉 `src/lib.rs` 的 `pub use sea_orm_arrow::arrow`、`src/entity/mod.rs` 的三处 `#[cfg(feature = "with-arrow")]` 声明与 `pub use arrow_schema::*`、`src/entity/active_model.rs` 的 `from_arrow` 与 `to_arrow` 两个 trait 默认方法，再删除 `src/entity/arrow_schema.rs`、`src/entity/with_arrow.rs`、`src/entity/ARROW.md` 与 `tests/{arrow,arrow_schema}_tests.rs`，以及 manifest 里对应的两个 `[[test]]` 条目。其余源码保持发布包原样。

**对 kxed 的影响。** 仓库不使用 sea-orm 的 Arrow 集成。`with-chrono` feature 仍可开启，但开启后依赖的 chrono 不在依赖树里，因此会编译失败；时间类型改用 `with-time`，审计列与业务时刻列写 `DateTimeUtc`。

副本另外在 `src/value/with_time.rs` 加了 `DateTimeUtc`：`time::OffsetDateTime` 的 newtype，`DeriveValueType` 之外手写 `Serialize`/`Deserialize` 走 RFC 3339，`Display` 与 `to_rfc3339_auto_si` 写出与 SQLite 绑定值逐字一致的文本。上游 `OffsetDateTime` 默认 serde 是 9 元组、`serde-human-readable` 写成空格分隔加 `+00:00:00`，两者都不能作为对外的 RFC 3339 表示，这个类型同时承担 kxed 的审计列、Fly 的业务时刻列与游标文本。`with-time` 因此额外打开 `time/formatting`、`time/macros`、`time/parsing`，`with-json` 额外打开 `serde`。

**改名。** 副本的 package 名是 `kxed-sea-orm`，`[lib] name` 仍是 `sea_orm`，根 `[workspace.dependencies]` 的 `sea-orm` 以 `package = "kxed-sea-orm"` 指向它。kxed 的 crate 直接使用只在副本里的 `DateTimeUtc`，副本若靠应用的 `[patch.crates-io]` 替换，漏写补丁的应用会在编译期失败，所以副本作直接依赖，应用不写补丁。应用经 `kxed_plugins::seaorm::sea_orm` 使用它，自己再依赖 crates.io 的 `sea-orm` 会得到另一个 crate，类型不互通。

**删除条件。** 触发源是 crates.io 上 sea-orm 出现 2.0.4 之后的版本且把 chrono 改成可选并去掉 `sea-orm-arrow` 的强制声明，同时 kxed 把 `DateTimeUtc` 移出副本。满足后删除副本与根、fuzz `Cargo.toml` 里的对应项，`[workspace.dependencies]` 的 `sea-orm` 改回上游版本，运行 `cargo xtask fuzz lock`，再按 `cargo xtask docs-check` 的补丁退场报告改掉仍提到 `third_party/sea-orm` 的 Markdown。

## sea-orm-migration 2.0.4

副本来自 crates.io 发布包 `sea-orm-migration-2.0.4`。`Cargo.toml` 把 `default` 改成 `[]`、删掉 `cli` feature 与各 feature 里的 `sea-orm-cli?/xxx` 项、删掉 `[dependencies.sea-orm-cli]`、`[dependencies.clap]` 与 `[dependencies.dotenvy]` 三段；`src/lib.rs` 删掉 `#[cfg(feature = "cli")] pub mod cli;`，`src/cli.rs` 删除。发布包里的 `sea-orm` 依赖已由上游关掉默认 feature 并只留 `schema-sync`，本副本沿用。

**上游缺陷。** 上游默认 feature 打开 `sea-orm/with-chrono`，chrono 因此回到依赖树；`sea-orm-cli` 是可选依赖，但它的声明同样把握手条目留在 `Cargo.lock`。两者都指向 [RUSTSEC-2026-0543](https://rustsec.org/advisories/RUSTSEC-2026-0543)。

**改名。** package 名是 `kxed-sea-orm-migration`，`[lib] name` 仍是 `sea_orm_migration`；它对 sea-orm 的依赖指向 `third_party/sea-orm`，与应用依赖的是同一份 `sea_orm`。

**删除条件。** 触发源是 crates.io 上 sea-orm-migration 出现 2.0.4 之后的版本且默认不开 `with-chrono`、不再声明 `sea-orm-cli`。满足后按 sea-orm 一节同样的步骤删除。

## 删除最后一个副本

下面两处检查以「`third_party/` 下至少还有一个副本」为前提，删到最后一个时不改它们，gate 或 release 会 FAIL：

| 删除 | 会 FAIL 的检查 | 要做的改动 |
|---|---|---|
| `third_party/` 下最后一个副本 | gate `advisory` 步（`tools/xtask/src/gate/advisory/patched.rs`）与 release `package` 步（`tools/xtask/src/package/consumers.rs`）在解析不到任何 `third_party/` 包时报错 | 两处改为没有副本时跳过，`advisory` 只审计根锁与 fuzz 锁 |
