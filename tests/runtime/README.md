# 进程级运行时验证

`cargo xtask default-process-smoke` 构建并启动真实的 `examples/full-backend` 和 `examples/hello` 进程。两个应用子进程都使用空环境，因此验证的是框架的零配置默认值，不受调用者 shell 中 `KXED_*`、`ROLE` 或 bind 变量影响。

```bash
cargo xtask default-process-smoke
```

门禁要求默认端口在运行前可用。full-backend 必须严格监听 `127.0.0.1:8080`、`127.0.0.1:9443`、`127.0.0.1:9444`、`127.0.0.1:7900` 和 `127.0.0.1:7901`，并调用同一个 Rust `protocol-smoke` 命令验证 HTTP、WebSocket、TCP、UDP、immediate/delayed Job、MapReduce、Cron、Event 和 Presence。随后门禁检查 `live_nodes=1`、`sessions=0`，并分别向两个进程发送 SIGTERM，要求 20 秒内以 code 0 退出。
