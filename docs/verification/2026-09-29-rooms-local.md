# 2026-09-29 本机 C2 游戏房间

`cargo xtask rooms-cluster` 连续 10 次 PASS，`f9cdc52c` 上另跑 1 次 PASS。10 次运行的工作树与 `f9cdc52c` 只差 rustfmt 排版。N=1 冻结、重启与 N=3 SIGSTOP、SIGKILL 之后，每个房间每一分都只落账一次，没有出现重复入账，也没有旧激活的回执计入新账本。

这一轮没有发现框架缺陷。

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | `f9cdc52c`（房间快照输出 fence 的改动在 `ed6989fe`） |
| binary | debug 构建的 `target/debug/kxed-full-backend`，由 harness 自行构建 |
| 放置 | local，同机回环，端口随机；多个进程共用一个 SQLite Task 库，Task 租期 3s、轮询 50ms，quorum 为 n/2+1 |
| 主机 | macOS 27.0，Apple M5 Max，18 核，128 GiB |

## 命令

```bash
for i in {1..10}; do cargo xtask rooms-cluster; done
```

10 次退出码都是 0，每次输出 `PASS: rooms-cluster`。判据见 [BENCH 第 3.5 节](../BENCH.md#35-resident-多进程门禁) C2 段落。

## 结果

| 项 | 11 次结果 |
| --- | --- |
| N=1 冻结 2s 后重新激活的房间 | 全部 0/4，冻结没有造成归属迁移 |
| N=1 SIGKILL 后同端口重启重新激活的房间 | 全部 4/4 |
| N=3 冷激活时每个房间只在一个进程上计入 `kxed_resident_active` | 全部成立，每进程房间数从 [8, 3, 1] 到 [4, 4, 4] |
| N=3 首个窗口全集群开始的结算 Task 数 | 全部等于 12 |
| N=3 SIGSTOP 最忙进程后换到新激活的房间 | 4 至 8 个，等于被冻结进程拥有的房间数 |
| N=3 SIGKILL 最忙进程后换到新激活的房间 | 4 至 8 个 |
| 首个窗口与 SIGCONT 后稳态窗口里没有执行成功的亲和转发 | 全部为 0 |
| settled 超过期望（重复入账） | 0 次 |

## 判据修正

harness 最初按两条判据检查亲和：非 owner 的 `kxed_task_route_total{scope="remote"}` 不增加，以及每个进程开始的结算数等于它拥有的房间数。按这两条跑出 3/10 FAIL，每次都是某个进程差 1 或 2。

共享库里的持久 Task 由任一执行进程领取，`kxed_task_started_total` 记在领取方，领取方再按亲和把执行转发给 owner，见 [`STORAGE.md`](../../capabilities/task/STORAGE.md)。因此非 owner 的领取与转发是设计内行为，这两条判据写错了。现在的判据是：全集群开始的结算数等于房间数，且 `kxed_task_remote_execute_total` 除 `executed` 以外的结局都不增加。

## 回归

同一 revision 上：

- `cargo test --locked -p kxed-example-full-backend` 20/20 PASS，含快照格式改变后的房间用例。
- `cargo test --locked -p xtask` 114/114 PASS。
- `cargo clippy --locked -p xtask -p kxed-example-full-backend --all-targets -- -D warnings` PASS。
- `cargo xtask code-shape` PASS。
