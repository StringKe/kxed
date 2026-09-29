# 2026-09-29 本机 C3 Fly 多租户后台

`cargo xtask fly-cluster` 连续 10 次 PASS，`2b6b5984` 上另跑 1 次 PASS。10 次运行的工作树与 `2b6b5984` 只差 rustfmt 排版和一条未使用的测试 import。N=1 与 N=3 真实 `examples/fly-tenant` 进程下，下列行为都成立：

- 登录、TOTP、行级授权、租户隔离与登录限流。
- SIGKILL 后 session 保留，重挂带回表单值，重放幂等。
- SIGSTOP 期间重提同一订单只落一行。

这一轮没有发现框架缺陷。

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | `2b6b5984`（example 在 `678edcc6`） |
| binary | debug 构建的 `target/debug/kxed-fly-tenant`，由 harness 自行构建 |
| 放置 | local，同机回环，端口随机；所有进程共用一个 SQLite 文件，其中保存账户、限流计数、TOTP、恢复码、session、认证记录与订单；种子密码每轮随机生成 |
| 主机 | macOS 27.0，Apple M5 Max，18 核，128 GiB |

## 命令

```bash
for i in {1..10}; do cargo xtask fly-cluster; done
```

10 次退出码都是 0，每次输出 `PASS: fly-cluster`。判据见 [BENCH 第 3.5 节](../BENCH.md#35-resident-多进程门禁) C3 段落。

## 结果

| 项 | 11 次结果 |
| --- | --- |
| 真实表单加 CSRF 登录 alice、bob、carol | 全部成功，N=3 下三人分落不同进程 |
| dave 的 TOTP 码 | 第一次接受，同一个码在另一个进程重放返回 401 |
| bob 修改 alice 的订单 | 服务端拒绝，行不变 |
| carol 访问 acme 数据（列表、直接 URL、切换租户） | 全部看不到 acme 行 |
| 列表总数 | 只统计本租户 |
| 同一账户连续 5 次错误密码 | 第 6 次起返回 429，随后正确密码同样返回 429 |
| N=1 SIGKILL 后同端口重启 | session 保留；旧 page 的事件拿到 remount 信号；重挂恢复表单值；同一 `event_id` 重放没有铸出第二个 page；保存重放只落一行 |
| N=3 非 owner 进程 GET 首屏 | 由 session owner 渲染，page tag 是 owner 的 |
| N=3 SIGSTOP page 所在进程 | 经存活进程提交的保存返回 503；在存活进程重新登录并重提同一订单；SIGCONT 发生在冻结后 1,508 至 2,174ms；重放旧消息后该订单只有一行 |
| N=3 WebSocket 经非 owner 进程代理 | 字段更新成功 |
| N=3 SIGKILL page owner | HTTP 拿到 remount 信号；重挂落到存活进程的新 tag；session 保留；经新 WebSocket 保存，HTTP 重放返回 200，订单只有一行 |

## example 侧的并发启动

三个进程同时打开一个新 SQLite 文件时，example 初版启动失败，报 `database is locked`，原因有两处：

- 首次切换 WAL 的锁升级直接返回 BUSY，不经过 busy handler。
- `CREATE TABLE IF NOT EXISTS` 在延迟事务里先读后写，升级写锁时同样直接返回 BUSY。

`examples/fly-tenant/src/db.rs` 的处理与框架 Task SQLite 存储（`capabilities/task/src/storage/sql/connection.rs`）一致：连接遇到 BUSY 时在 10s 内重试，建表放进 IMMEDIATE 事务。框架代码不受影响。

## 回归

同一 revision 上：

- `cargo test --locked -p kxed-example-fly-tenant` 11/11 PASS，覆盖租户与行级规则，以及 TOTP 与恢复码只能使用一次。
- `cargo test --locked -p xtask` 115/115 PASS。
- `cargo clippy --locked -p xtask -p kxed-example-fly-tenant --all-targets -- -D warnings` PASS。
- `cargo fmt --all -- --check` PASS。
- `cargo xtask code-shape` PASS。
