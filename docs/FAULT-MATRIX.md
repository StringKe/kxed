# 故障矩阵

本页按能力、故障与后端列出故障场景的最近运行证据。PASS 链接运行记录，UNKNOWN 链接 [已知问题](KNOWN-ISSUES.md) 里的对应行，后端不支持该能力或该故障对它没有意义时写「不适用」。判据写在各自的轮次、命令与用例里，本页只做索引。

新增故障场景、给轮次加后端或补齐证据时，在同一提交里改本页对应的格子。格子只写 PASS、UNKNOWN 或不适用；写 UNKNOWN 的格子必须在已知问题里有一行，写明缺少的条件与解除方法。

## 故障的做法

| 故障 | 做法 |
| --- | --- |
| 停机 | `docker stop` 数据源容器，之后再启动 |
| 冻结 | `docker pause` 数据源容器：连接保持，服务端不应答 |
| 黑洞 | iptables 丢弃发往数据源的包：连接不报错，也收不到回包 |
| 服务器时钟跳变 | faketime 镜像让数据源服务器的时钟前跳或后跳 |
| 慢盘、写满 | 冻结或写满 Task 库所在的卷 |
| 数据源分区 | 一个应用进程与数据源之间断开，其余进程照常 |
| 进程故障 | 对应用进程 SIGKILL、SIGSTOP 或在 drain 中途停止 |

## 存储与数据源

| 能力 | 故障 | SQLite | PostgreSQL | MySQL | TiDB | Redis | Valkey |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Task、Cron 与 durable 发布（应用层，`cargo xtask db-outage`） | 停机、冻结、黑洞 | 不适用 | [PASS](verification/2026-10-13-70dbdb63-r49-r5.md) | [PASS](verification/2026-10-13-70dbdb63-r49-r5.md) | [PASS](verification/2026-10-13-70dbdb63-r49-r5.md) | [PASS](verification/2026-10-13-70dbdb63-r49-r5.md) | [PASS](verification/2026-10-13-70dbdb63-r49-r5.md) |
| Task 存储（存储层，`task-sql-pause` 与 `task-kv`） | 冻结 | 不适用 | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果) | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果) | [UNKNOWN](KNOWN-ISSUES.md#缺少验证证据) | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#结果) | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果) |
| Task 存储（存储层，`task-sql-blackhole`） | 黑洞 | 不适用 | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果) | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果) | [UNKNOWN](KNOWN-ISSUES.md#缺少验证证据) | 只有应用层一行 | 只有应用层一行 |
| Task 存储（`task-sql-clock` 与 `task-kv`） | 服务器时钟跳变 | 不适用 | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果) | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果) | [UNKNOWN](KNOWN-ISSUES.md#缺少验证证据) | [UNKNOWN](KNOWN-ISSUES.md#缺少验证证据) | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果) |
| Task 存储（`cargo xtask slow-disk`） | 慢盘 | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果) | [UNKNOWN](KNOWN-ISSUES.md#缺少验证证据) | [UNKNOWN](KNOWN-ISSUES.md#缺少验证证据) | [UNKNOWN](KNOWN-ISSUES.md#缺少验证证据) | [UNKNOWN](KNOWN-ISSUES.md#缺少验证证据) | [UNKNOWN](KNOWN-ISSUES.md#缺少验证证据) |
| Task 存储（`cargo xtask disk-full`） | 写满 | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果) | [UNKNOWN](KNOWN-ISSUES.md#缺少验证证据) | [UNKNOWN](KNOWN-ISSUES.md#缺少验证证据) | [UNKNOWN](KNOWN-ISSUES.md#缺少验证证据) | [UNKNOWN](KNOWN-ISSUES.md#缺少验证证据) | [UNKNOWN](KNOWN-ISSUES.md#缺少验证证据) |
| Task 存储（`kxed-task-orchestrator --datasource-partition`，单机 docker 放置） | 数据源分区 | 不适用 | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果) | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果) | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果) | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果) | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果) |
| Cron 多进程场景（`process::cron` 与 `cron_process`） | 进程故障 | [PASS](verification/2026-10-14-8bcc43d1-r49-r7.md) | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果) | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果) | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果) | [PASS](verification/2026-10-14-8bcc43d1-r49-r7.md) | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果) |
| durable Event（`event-durable` 的 `outage_` 一步） | 停机 | 不适用 | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果) | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果) | [UNKNOWN](KNOWN-ISSUES.md#缺少验证证据) | [PASS](verification/2026-10-14-b1d44132-r49-r8.md) | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果) |
| Resident SQL 存储（`resident-sql`） | 停机、冻结、黑洞 | 不适用 | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果) | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果) | [UNKNOWN](KNOWN-ISSUES.md#缺少验证证据) | 不适用 | 不适用 |
| Auth SQL 存储（`auth-sql-pause` 与 `auth-sql-blackhole`） | 冻结、黑洞、单实例分区 | 不适用 | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果) | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果) | [UNKNOWN](KNOWN-ISSUES.md#缺少验证证据) | 不适用 | 不适用 |
| Fly 业务库（db-outage 的 fly-tenant 格子） | 停机、冻结、黑洞 | 不适用 | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果) | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果) | [UNKNOWN](KNOWN-ISSUES.md#缺少验证证据) | 不适用 | 不适用 |
| Session Redis 存储（db-outage） | 停机、冻结、黑洞 | 不适用 | 不适用 | 不适用 | 不适用 | [PASS](verification/2026-10-13-70dbdb63-r49-r5.md) | [PASS](verification/2026-10-13-70dbdb63-r49-r5.md) |
| notify outbox | 业务库停机、冻结、黑洞 | 不适用 | [UNKNOWN](KNOWN-ISSUES.md#缺少验证证据) | [UNKNOWN](KNOWN-ISSUES.md#缺少验证证据) | [UNKNOWN](KNOWN-ISSUES.md#缺少验证证据) | 不适用 | 不适用 |
| notify outbox（`relays_survive_kill_and_stop`） | relay 进程 SIGKILL 与 SIGSTOP | [PASS](verification/2026-10-13-071d8120-r49-wave-b.md) | [UNKNOWN](KNOWN-ISSUES.md#缺少验证证据) | [UNKNOWN](KNOWN-ISSUES.md#缺少验证证据) | [UNKNOWN](KNOWN-ISSUES.md#缺少验证证据) | 不适用 | 不适用 |

SQLite 是本机文件，没有连接可停、可冻结或可断，停机、冻结、黑洞、时钟跳变与数据源分区对它不适用；它的故障由慢盘、写满与进程冻结覆盖。Redis 与 Valkey 上 Task 存储的存储层黑洞没有单独的轮次，只有 db-outage 的应用层判据。

## 对象存储上传

| 故障 | 进程内替身存储 | RustFS（S3 协议） |
| --- | --- | --- |
| 请求体中途出错、请求被丢弃、存储停滞 | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果)（gate 的 test 步，`plugins/object-store/tests/object_store/upload/mod.rs`） | 不适用 |
| 正常路径的单次写入与分片上传 | 同上 | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#结果)（`upload-s3`） |
| S3 端点在分片上传中途停机或冻结 | 不适用 | [UNKNOWN](KNOWN-ISSUES.md#缺少验证证据) |

## 网络分区

| 能力 | 放置 | 证据 |
| --- | --- | --- |
| Task Fabric 分区（`reliability --only task-partition`） | 单机 docker | [PASS](verification/2026-10-13-f81f68ee-r49-r2.md) |
| Task Fabric 分区（`reliability --only task-partition`） | 多机 ssh | [UNKNOWN](KNOWN-ISSUES.md#缺少验证证据) |
| Resident 的 R10 五种分区与 R11（`kxed-resident-orchestrator`，场景见 [BENCH 第 3.5 节](BENCH.md#35-resident-多进程门禁)） | 单机 docker | [PASS](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果) |
