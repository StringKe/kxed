# 进程级运行时验证

`cargo xtask default-process-smoke` 构建并启动真实的 `examples/full-backend` 和 `examples/hello` 进程。两个应用子进程都使用空环境，因此验证的是框架的零配置默认值，不受调用者 shell 中 `KXED_*`、`ROLE` 或 bind 变量影响。

```bash
cargo xtask default-process-smoke
```

门禁要求默认端口在运行前可用，之后按顺序断言：

1. full-backend 启动后，其自带配置（`examples/full-backend/config/`）显式写入的端口必须被占用且可经 `127.0.0.1` 访问，包括 Fabric 的 bind（框架自身默认是内核分配端口）：`127.0.0.1:8080`、`127.0.0.1:9443`、`127.0.0.1:9444`、`127.0.0.1:7900` 与 `127.0.0.1:7901`。harness 只断言 `AddrInUse` 与 `127.0.0.1` 可达，不校验进程实际绑定的具体地址。
2. 调用同一个 Rust `protocol-smoke` 命令（不带 `--wait-for-cron`）验证 HTTP、WebSocket、TCP、UDP、immediate/delayed Task、MapReduce、Event 和 Presence。
3. 用 operator JWT 调 `POST /cron/tick` 建一份每秒触发的 Cron 计划，刚就绪时的 503 在 10 秒内重试。启动时注册的 `0/30` 心跳要到墙钟 :00 或 :30 才首次触发，门禁不等它。
4. 向 `/rooms/default-smoke` 提交一次计分，要求 20 秒内房间快照以 `round=1 pending=0 settled=7` 开头（其后是当前激活的 `fence`）：`Resident::tick` 在 owner 进程上封盘，带 `TaskAffinity` 的结算 Task 回到同一进程写回房间。同时要求 `/metrics` 上 `kxed_resident_tick_total>0`、`kxed_resident_tick_error_total=0`、`kxed_placement_primed=1` 与 `kxed_resident_call_total{outcome="ok"}>=3`。
5. 房间断言之后，要求 35 秒内 `/metrics` 上 `kxed_task_cron_occurrence_total{outcome="accepted"}>0` 且 `kxed_task_start_total{mode="normal",trigger="cron"}>0`。
6. 检查 `kxed_fabric_live_nodes=1`、`kxed_fabric_sessions=0` 两个 `/metrics` 指标。
7. 分别向 full-backend 和 hello 两个进程发送 SIGTERM，要求各自在 20 秒内以 code 0 退出。hello 验证默认 HTTP 响应体、没有 Task 声明时的 `down --force` 与 `up`（工作目录下出现 `kxed-maintenance` 文件，`/` 回 503，`up` 后回 200）与 SIGTERM 退出，不启动业务协议或 Fabric 端口。

本目录只做 `N=1` 单进程验证：覆盖单个零环境进程的默认端口、协议 round-trip 与退出行为，不启动第二个节点、不验证跨进程放置、接管或路由。多进程验证不在本目录：Resident owner 的 SIGKILL 与 SIGSTOP 接管由 `benchmark/` 的 `kxed-resident-orchestrator` 承担（[`docs/BENCH.md` 第 3.5 节](../../docs/BENCH.md#35-resident-多进程门禁)）；真实 full-backend 进程上的业务场景与故障注入由 `cargo xtask rooms-cluster`、`mixed-cluster`、`fly-cluster`、`db-outage`、`disk-full`、`slow-disk` 承担，命令表见 [`tools/xtask/README.md`](../../tools/xtask/README.md)。
