# 2026-10-04 B645 持久 Task 过期与 Redis 回复错位

## 结论

[2026-09-29 C4 记录](2026-09-29-db-outage-local.md#未定位的失败b645) 里 Valkey 冻结恢复后出现的瞬时 404（B645）有四个候选机制。本次改动后：

| 编号 | 候选机制 | 现在的结局 | 状态 |
| --- | --- | --- | --- |
| P1 | 墙钟前跳后 `inspect` 把未到期记录读成过期 | 宽限期内读成 410 `task_result_expired`，与 404 可区分 | 改动生效；faketime 用例 UNKNOWN（缺镜像） |
| P2 | 墙钟前跳后 `prune` 删除记录 | `prune(limit, grace)` 只删 `expires + grace` 已到的终态记录，宽限期内仍读成 410 | 同上 |
| P3 | 墙钟前跳后 `admit` 顺带清理删除记录 | 同 P2 | 同上 |
| P4 | Redis 回复与请求错位 | 脚本回复套 `[nonce, reply]` 封套，错位时读返回 `Unavailable`、写返回 `CommitUnknown`，并写 error 日志 `Redis reply does not belong to this call` | 检出能力 PASS；fred 内错位的具体机制 UNKNOWN |

历史上的瞬时 404 与 P4 最相容，但没有直接证据。坐实条件：20 轮 `db-outage` 循环中出现带 `expected_nonce` 的错位日志。

## 代码身份

验证在 `e6c0f23e`（分支 `fix/W2-b645-task-storage`）上运行。它 rebase 进 `main` 后对应 `54efbeba`、`d1f90574`、`4cec2e55` 三个提交，`capabilities/task` 与 `tools/xtask/src/db_outage` 两处与 `e6c0f23e` 没有差异。

## 改动摘要

- `TaskStore::inspect` 返回 `Inspection::{Found, Expired, Absent}`；`TaskStore::prune` 增加 `grace` 参数，持久 dispatcher 传 `result_ttl`，终态记录物理留存最长约 2×result_ttl。
- `TaskLookupError::Expired`、`TaskStatusError::Expired` 与持久路径上的 `ResultReadError::ResultExpired` 映射为 410；404 只表示从未存在、已回收或类型不符。
- Redis 脚本回复改为 `[nonce, reply]`，`get` 与 `inspect` 的回复带 `found`、`expired`、`absent` 标签；namespace 数据格式不变，`:format` 仍为 1。
- `cargo xtask db-outage` 的 PASS 行新增 `read_expired=` 与 `reply_mismatch=`，`reply_mismatch>0` 判 FAIL。

## 运行结果

| 项 | 命令或用例 | 结果 |
| --- | --- | --- |
| 保留期合同 | `store_contract` 的 `an_expired_record_stays_distinguishable_from_absent_until_the_grace_ends` | PASS |
| 回复完整性 | `storage_redis` 的 `reply_integrity` 代理用例，Redis 与 Valkey 各一轮 | PASS，只证明错位能被检出 |
| C4 Valkey | `cargo xtask db-outage valkey` 1 次：stop 与 pause，N=1 与 N=3 | PASS，`reply_mismatch=0`、`read_not_found=0`、`read_expired=0` |
| C4 Valkey 黑洞 | `cargo xtask db-outage valkey` 的 blackhole | UNKNOWN，本次没有运行 |
| 墙钟前跳 | faketime 用例 | UNKNOWN，缺 faketime 镜像 |
| 宽限期的容量影响 | 持久后端在宽限期下的存储与 Redis 内存峰值 | UNKNOWN，见 [BENCH 第 2.1 节](../BENCH.md) |
