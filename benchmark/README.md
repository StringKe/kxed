# benchmark

本目录包含当前 `kxed` 产品实现的 release 性能、容量和多进程行为门禁。所有 binary 都属于根 Cargo workspace，使用根 `Cargo.lock`，直接链接当前 `kxed`、`kxed-fabric` 和 `kxed-presence` 实现。

```bash
cargo build --locked --release -p kxed-bench --bins
./target/release/kxed-gates
KXED_N=10 ./target/release/kxed-orchestrator
./target/release/kxed-resident-orchestrator
```

`kxed-gates` 先打印 B0 宿主基线：一条不含任何 kxed 代码的 tokio `mpsc` 加 `oneshot` 串行往返，INFO-only、没有门槛，用来区分框架回归与宿主唤醒延迟塌陷。随后运行单进程、双端和 framework 门禁，最后完成 N=1/2/4/8/10 容量 sweep。F0 用一个真实 `App` 验证统一 config、plugin readiness、lifecycle、security header、memory session 和 JWT identity。F1 覆盖 immediate Task acceptance 到业务完成，F2 覆盖 delayed admission、可重试 cancel 和到期执行，F3 覆盖 MapReduce ordered reduce、主动取消、全 runtime partition 上限和本地零序列化。Task 与 MapReduce 门禁从公开 `/metrics` 复核最终资源归零和 outcome counter。

`kxed-node` 是多进程节点，`kxed-orchestrator` 编排真实 OS 进程。门槛、固定参数、结果语义和证据边界以 [`../docs/BENCH.md`](../docs/BENCH.md) 为准。

`kxed-resident-node` 是一个普通 `kxed::App`：声明以 `KXED_RESIDENT_STORE` 目录文件为存储的 `Counter` Resident。存储记录 `<fence> <value>`，写入按 fence 做 compare-and-set，fence 小于已记录值的迟到写入被拒绝并计数。它暴露四条端点：`POST /counter/{id}` 返回执行进程 pid、计数与 fence；`POST /block/{id}?millis=N` 让 handler 同步阻塞到存储目录出现 `<id>.release` 或到达上限；`GET /stored/{id}` 直接读存储文件；`GET /probe` 返回本进程 handler 实际执行次数与 CAS 拒绝次数。

`kxed-resident-orchestrator` 启动 3 个这样的进程（`fabric.placement.quorum = 2`，显式 `KXED__FABRIC__NODE_ID` 与 `KXED__FABRIC__GENERATION`，并设置 `KXED__FABRIC__PSK`），按 R0 汇合、R1 稳态、R2 SIGSTOP owner、R3 SIGCONT 恢复、R6 quorum 收缩、R7 SIGCONT 越权检测、R4 SIGKILL owner、R8 同 NodeId 重启、R9 SIGTERM 优雅交接、R5 SIGTERM 清退的顺序驱动同一实体。全局账本断言每次成功调用恰好加一，并断言同一 key 的每次接管 fence 严格递增：双 owner、陈旧实例复用或 fence 回退都会被判 FAIL。它同时是 PSK 握手下 mesh 形成、冻结恢复与 SIGKILL 接管的唯一多进程证据。

R6 冻结三进程里的两个，断言存活者在探针 TTL 内 degraded 且原因为 `quorum`，已激活 key 与冷 key 的调用都被拒为 `Unavailable`，租约失效后已激活实体被整体停用，恢复一个进程后 degraded 归零且计数从存储值延续。`/readyz` 的 30 秒翻转是可选断言，置 `KXED_RESIDENT_READYZ=1` 才跑。R7 在 owner 的一次长 handler 里冻结它，接管方写入若干次之后再放它回来：旧 owner 的迟到写入必须被 fence CAS 拒绝，已排队但未执行的 envelope 必须直接落到 `Unavailable`，存储值与 fence 都不回退。R8 用同一个 NodeId、递增一代重新拉起 R4 里被杀的进程，断言它重新赢回同一个 key、接管握手拿到 `released` 或 `absent`、全集群同一时刻只有一个激活实例。R9 在 SIGTERM owner 期间持续调用，断言接任者拿到确定的握手结论、旧进程退出码为 0，且调用方只看到成功或可重试的拒绝。

失败时保留临时目录并打印路径，`node-<index>-<generation>.log` 是进程 stderr，`store/` 是实体存储。默认从同目录解析 `kxed-resident-node`，也可用 `KXED_RESIDENT_NODE_BIN` 指定。网络分区不在该门禁内。

本目录不保存传输选型原型。新增 benchmark 必须调用产品公开或内部稳定实现，使用 release build，输出可机器判定的 PASS/FAIL，并为资源上限、退出路径和测量环境提供可复现证据。
