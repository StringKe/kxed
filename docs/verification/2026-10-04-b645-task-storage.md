# 2026-10-04 B645 持久 Task 过期与 Redis 回复错位

## 结论

[2026-09-29 C4 记录](2026-09-29-db-outage-local.md#未定位的失败b645)里 Valkey 冻结恢复后出现过一次瞬时 404（B645），有四个候选机制。四个机制都已逐一验证。每个机制都能产生 404，但都已排除为 B645 那一次的原因，并且现在都有防护和检测。

| 编号 | 候选机制 | 机制本身 | 作为 B645 的原因 | 现在的防护与检测 |
| --- | --- | --- | --- | --- |
| P1 | 服务器墙钟前跳超过 result_ttl，`inspect` 把未到期记录读成不存在 | 证实：旧逻辑在前跳 +400s 后立即读成 404，回拨后恢复可见 | 排除，依据见下文「P1 至 P3 为什么不是 B645」 | 宽限期内读成 410 `task_result_expired`；前跳计入 `kxed_task_storage_clock_jump_total` |
| P2 | 前跳后 `prune` 物理删除记录 | 证实：旧逻辑前跳后 prune 删除记录，回拨后仍是 404 | 排除，同上；删除是永久的，与瞬时现象不符 | `prune(limit, grace)` 只删除 `expires + grace` 已到的记录 |
| P3 | 前跳后同一幂等键重提，`admit` 删除旧记录 | 证实：旧逻辑与 `54efbeba` 至 `eec81694` 的代码都会在宽限期内把旧记录读成 404 | 排除，同上 | 本次修复：重用过期记录的幂等键时，只把键改指新记录，旧记录保留到宽限期结束 |
| P4 | Redis 回复与请求错位，别的调用的 nil 被当成本次结论 | 证实 fred 有一条错位路径，已打补丁修复 | 排除这条路径：Task 脚本的回复不可能是触发它的形状。其他路径在约 13.9 万次故障注入调用与 25 轮 db-outage 中都没有出现错位 | 脚本回复套 `[nonce, reply]` 封套，错位时报 503 或 `CommitUnknown`，写 error 日志；db-outage 遇到 `reply_mismatch>0` 判 FAIL |

**唯一无法排除的条件：** B645 那次运行发生在 `04d89cc9` 的第 1 次 `cargo xtask db-outage`，没有保留服务器 `TIME`、记录内容、`:expires` 分数，也没有错位日志。如果那次是 fred 中实验没有覆盖到的错位，而且出现频率低于下面实验的检出率，现有证据无法排除。这种错位再出现时，nonce 封套会把它报成 503 和 `Redis reply does not belong to this call` 日志，不会再表现为 404。

## 代码身份

| 提交 | 内容 |
| --- | --- |
| `1c9013de` | fred 补丁：没有发过订阅命令的连接上，形似 pubsub 帧的数组回复交给队首命令 |
| `4dc9d542` | 过期记录的幂等键被重用时，只把键改指新记录，Redis 与 SQL 都如此；新增合同用例 `a_reused_idempotency_key_keeps_the_expired_record_until_the_grace_ends` |
| `ccfe14c6` | `kxed-test-valkey-faketime:local` 镜像（compose `tools` profile 的 `valkey-faketime`）、墙钟前跳用例 `clock_jump`、fred 回复配对用例 `reply_pairing` |

20 轮 Valkey 与 5 轮 Redis 的 `db-outage` 跑在 `eec81694` 上。这个版本已带 nonce 封套与宽限期，没有 fred 补丁。fred 补丁只影响形似 pubsub 帧的回复，Task 脚本不会产生这种回复。最终代码另跑的轮次见「运行结果」。

## P1 至 P3：墙钟前跳

镜像以 `valkey/valkey:9.0.4-alpine`（`sha256:107b2031…`，与 `task-valkey` 同版本）为基础，加装 alpine 的 `libfaketime` 0.9.13。`LD_PRELOAD` 加载 `libfaketimeMT.so.1`，`FAKETIME_TIMESTAMP_FILE` 指向 `/var/lib/faketime/offset`，同时设置 `FAKETIME_NO_CACHE=1` 与 `FAKETIME_DONT_FAKE_MONOTONIC=1`。运行中改偏移文件，`TIME` 与 Lua 里的 `redis.call('TIME')` 立即跳变，monotonic 时钟不变，效果等同 NTP 步进。偏移只接受纯秒数（`+400`），写成 `+400s` 时 libfaketime 报 `invalid time offset`，Valkey 随即退出。

**最终代码：** `capabilities/task/tests/storage_redis/clock_jump.rs` 的 `a_wall_clock_jump_past_the_result_ttl_reads_as_gone_until_the_grace_ends` 自己起停一个专用容器，用真实的 `TaskService` 与 `RedisTaskStore` 跑，result_ttl 为 300s。测试结果 PASS。断言如下：

1. 带幂等键提交一个 Task 并等它成功。
2. 墙钟前跳 +400s，确认服务器时钟前进至少 400,000ms。之后 `result()` 返回 `ResultExpired`，`status()` 返回 `Expired`，`lookup()` 返回 `Expired`，HTTP 都是 410。
3. 按持久 dispatcher 的参数调用 `prune(64, result_ttl)`，删除 0 条。同一幂等键重提，得到新 id 并成功执行；旧 id 仍读成 `Expired`。
4. 前跳到 +700s，超过 result_ttl 加宽限期。prune 删除旧记录，旧 id 读成 `NotFound`，HTTP 404。

修复 P3 之前，同一用例在第 3 步失败：同键重提把旧记录删掉，旧 id 读成 `NotFound`。

**旧逻辑对照：** 在 `65070a3a` 的快照上用同一镜像跑对照用例。对照用例只在本次实验中使用，没有提交。结果如下：

| 步骤 | 旧逻辑的结果 |
| --- | --- |
| 前跳 +400s | 服务器时钟前进 400,059ms，两个已成功 Task 的 `result()` 与 `lookup()` 都返回 `NotFound`，HTTP 404（P1） |
| 回拨到 +0 | 两个 Task 都恢复可读 |
| 再前跳 +400s 后，用第一个 Task 的幂等键重提，再 `prune(64)` | 重提得到新 id（P3），prune 删除 1 条（P2） |
| 回拨到 +0 | 两个 Task 都是 404，删除是永久的 |

### P1 至 P3 为什么不是 B645

- 现象是同一进程先读到 `succeeded`，1ms 后读结果得到 404。记录刚结算，`expires` 在结算后约 5 分钟。要在这 1ms 里跨过 `expires`，服务器墙钟必须在这 1ms 内前跳约 5 分钟。
- OrbStack VM 的墙钟只在宿主睡眠、唤醒后校时时才会步进。`pmset -g log` 显示，宿主在 2026-09-29 09:21:12 完全唤醒，18:29:34 才再次进入睡眠，中间没有 Sleep 或 DarkWake 记录。B645 所在的运行在 `04d89cc9`（10:37:55 提交）与 `1472e8c3`（12:29:26 提交）之间，落在这个区间内。
- 本次 25 轮 `db-outage` 中，`clock_jump_forward` 与 `clock_jump_backward` 都是 0，存储时钟偏差在 -18ms 到 0ms 之间。
- P2 与 P3 删除的记录回拨后也读不到，但 B645 是一次瞬时现象，两者不符。

## P4：Redis 回复错位

### fred 中证实的错位路径

每个读到的帧在交给队首命令之前，都会先经过 `check_pubsub_message`。上游 fred 会把两类数组当成订阅帧：

- 首元素是 `subscribe`、`psubscribe`、`unsubscribe` 等、长度为 3 到 4 的数组，被当作订阅确认丢弃。
- 首元素是 `message`、`pmessage`、`smessage` 的 RESP2 数组，被 `into_resp3` 改写成 push 帧，转给订阅者。

被吞掉的帧不出队，队首命令拿到的是下一条命令的回复，这条连接上之后的每个回复都错后一位。任何帧到达都会清空 unresponsive 计时，所以错位一直持续到连接因为别的原因断开。

复现结果：

- 真实 Redis 8.10.1（`kxed-test-redis`）与 Valkey 9.0.4（`kxed-task-test-valkey`）上，`LRANGE` 读取内容为 `["message", "news", "hello"]` 的列表，同时并发一条 `GET`。`LRANGE` 拿到的是 `GET` 的回复 `["marker"]`，两个后端都是 FAIL。
- FakeRedis 上的 `array_replies_shaped_like_pubsub_frames_stay_paired_with_their_commands` 同样 FAIL。

打补丁后，上面三个用例都 PASS。补丁内容与删除条件见 [`third_party/README.md`](../../third_party/README.md)。

这条路径不是 B645 的原因：

- Task 存储有自己的 fred pool，不与 session 共用连接。
- `04d89cc9` 上 Task 脚本的数组回复，首元素是 JSON 字符串、数字或嵌套数组；现在的首元素是 nonce。两者都不会命中上面的判定。

### 其他路径：静态审查

审查对象是 fred 10.1.0 副本的 centralized 路径。

- 先入队再写出：`router/utils.rs` 的 `write_command`。
- 回复按 FIFO 配对：`router/centralized.rs` 的 `process_response_frame`。
- 写出失败时，整条连接作废，在途命令全部收到错误。
- fred 自己的命令超时只丢弃接收端，已写出的命令仍在队列里占位，回复由它自己的槽位消费。
- 调用方丢弃 future 时，drop guard 只让还没写出的命令整条跳过，入队与写出仍然一一对应。
- 重连换成新 socket、新 codec 和空队列。握手命令在独占连接上一问一答，完成后才交给 router。

`04d89cc9` 的 fred 只有 Backpressure 补丁，没有 drop guard，`eval` 也用 `pool.next()`。这些差别不影响上面的配对规则。

### 其他路径：故障注入实验

实验用例是 `capabilities/task/tests/storage_redis/reply_pairing.rs` 的 `fred_replies_stay_paired_through_pause_kill_restart_and_blackhole`，设置如下：

- 4 连接的 pool，32 个并发调用方，每次调用 `EVAL "return ARGV[1]"` 回显本次随机 token。
- 回复体积在 0、1KiB、256KiB、2MiB 中随机，外层期限在 1ms 到 3s 之间随机。
- 依次注入：`docker pause` 1s 与 5s、`CLIENT PAUSE 3000 ALL`、`CLIENT KILL TYPE normal`、`docker restart -t 0`、iptables 黑洞 5s。

判据是每个成功回复都必须等于本次调用的 token。

| fred 与配置 | 后端 | 配对成功 | 错位 | 报错 | 调用方放弃 |
| --- | --- | --- | --- | --- | --- |
| 当前副本（补丁前），与 `RedisTaskStoreConfig::pool` 相同的配置，`next_connected` | Valkey | 37,029 | 0 | 181 | 484 |
| 同上 | Redis | 23,956 | 0 | 181 | 509 |
| `04d89cc9` 的副本，当时的配置（没有 unresponsive 与 keepalive），`pool.next()` | Valkey | 51,192 | 0 | 166 | 509 |
| 同上 | Redis | 27,227 | 0 | 180 | 528 |

## 运行结果

`db-outage` 统一设置 `KXED_DB_OUTAGE_NETFILTER_IMAGE=kxed-test-netfilter:local`，经 127.0.0.1 的发布端口连接，与 B645 当时的接入方式相同。每轮覆盖 stop、pause、blackhole 三种故障，N=1 与 N=3 各一次。

| 项 | 命令或用例 | 结果 |
| --- | --- | --- |
| C4 Valkey 20 轮（`eec81694`） | `cargo xtask db-outage valkey` | 20/20 PASS，120 个格子全部 PASS（stop、pause、blackhole 各 40 个），1,440 个持久 Task。`read_not_found=0`、`read_expired=0`、`reply_mismatch=0`、`clock_jump_forward=0`、`clock_jump_backward=0`、`lost=0`，存储时钟偏差 -18ms 到 0ms，结算 10.3s 到 23.9s |
| C4 Redis 5 轮（`eec81694`） | `cargo xtask db-outage redis` | 5/5 PASS，30 个格子全部 PASS，360 个持久 Task。上面各项计数全部为 0，存储时钟偏差 -13ms 到 0ms |
| C4 最终代码（`ccfe14c6`） | `cargo xtask db-outage valkey` 3 轮、`redis` 2 轮 | 5/5 PASS，30 个格子全部 PASS，上面各项计数全部为 0，存储时钟偏差 -4ms 到 2ms |
| 墙钟前跳 | `clock_jump`（最终代码）与旧逻辑对照（`65070a3a`） | PASS；旧逻辑按上文复现 404 |
| 回复配对 | `reply_pairing`，以及当前与历史 fred 的四组实验 | 全部 PASS，错位 0 |
| fred 错位回归 | `lifecycle` 的 `pairing`；`real_server` 的 `list_values_shaped_like_pubsub_frames_keep_replies_paired` | 补丁前 FAIL，补丁后 PASS；`cargo xtask services rounds --only redis` PASS |
| 保留期合同 | `store_contract` 的两个 retention 用例 | Redis、Valkey、PostgreSQL、MySQL、SQLite 都 PASS |
| Task KV 轮次 | `cargo xtask services rounds --kv redis\|valkey --only task-kv` | 各 81/81 PASS，含 `clock_jump`、`reply_pairing` |
| Task SQL 轮次 | `cargo xtask services rounds --sql pg\|mysql --only task-sql` | PostgreSQL 294/294 PASS。MySQL 最后连续 2 次 290/290 PASS；之前 3 次中各有 1 到 2 个时序用例失败，失败用例每次不同。失败的 `claim_admission` 两个用例单独重跑 PASS，在 `eec81694` 上同样间歇失败。运行期间主机 load average 约 33，来自其他项目 |
| SQLite 与 plugin | `cargo nextest run -p kxed-task -p kxed-plugin-redis --all-targets --all-features` | 668/668 PASS |
| 静态检查 | `cargo clippy -p kxed-task -p kxed-plugin-redis -p xtask --all-targets --all-features -- -D warnings`、`cargo fmt --all -- --check` | PASS |
| 宽限期的容量影响 | 持久后端在宽限期下的存储与 Redis 内存峰值 | UNKNOWN，见 [BENCH 第 2.1 节](../BENCH.md) |
