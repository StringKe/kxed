# 运维概览

本页汇总 kxed 应用从打包镜像、上线部署、单机扩多节点到接入监控告警的完整运维入口。单机模式与多节点集群运行同一个编译产物（binary），切换部署规模只需调整配置文件与环境变量，不用改动业务代码。

```mermaid
flowchart LR
    s1["1. 打包镜像与隔离运维端口<br/>deploy/README.md"] --> s2["2. 选择部署环境上线<br/>Compose · EC2 · K8s"]
    s2 --> s3["3. 从单节点横向扩多节点<br/>SCALING.md"]
    s3 --> s4["4. 接入监控面板与线上排障<br/>Prometheus · 常见问题"]
```

## 进程守护与测试部署选型

从本机测试、单机裸跑演进到多节点生产编排，按下表选择对应的守护与部署方式：

| 阶段与运行环境 | 推荐方式 | 核心命令与入口 |
| --- | --- | --- |
| Linux 服务器单二进制一键自部署 | 内建自部署与原子升级 | `scp ./my-app server:/tmp/ && sudo /tmp/my-app install`（免 root 加 `--user`，旧版自动留存 `.prev`，卸载用 `./my-app uninstall`） |
| 本机 macOS / Linux 快速测试与常驻 | 内建初始化与跨平台服务管理 | `./my-app install`、`setup`、`service show/add/status/run` |
| 无 systemd / launchd 的便携或跳板机常驻 | 内建便携式前台守护 | `service run [--workdir <dir>]`（退避拉起并转发停机信号） |
| Linux 云主机 / 裸机单机与多机 | systemd system / `--user` 守护 | `install`、`service add/update/start/stop/restart/enable/disable`，详见 [EC2 部署](../deploy/ec2/README.md) |
| 单机多组件联调与容器化部署 | Docker Compose 五套拓扑 | `docker compose up`，详见 [Docker Compose 部署](../deploy/compose/README.md) |
| 弹性扩缩与多副本滚动发布 | Kubernetes + Kustomize | `kubectl apply -k`，详见 [Kubernetes 部署](../deploy/k8s/README.md) |

发布、重启与值班观测可直接串联三条内建状态链路（完整参数见 [内建命令](guide/04-commands.md#内建命令)）：

- **启动就绪等待**：启动后执行 `probe ready --wait` 轮询 `/readyz`（存活检查用 `probe live --wait`），免 `curl` 且未就绪时以退出码 `69` 失败。
- **下线前任务排空**：停机或切流前执行 `drain --wait` 通知管理端口 `/drain/tasks` 并等待在途任务归零（`drain --status` 仅查询）。
- **原生 `sd_notify` 状态与看门狗**：systemd 托管下进程自动上报 `READY=1` 与 `STATUS=Ready`，进入 `drain_delay` 摘流期切为 `STATUS=Draining`，进入停机阶段发送 `STOPPING=1` 与 `STATUS=Stopping`，并按 `WATCHDOG_USEC` 周期发送 `WATCHDOG=1` 喂狗。

## 按目标环境选手册

| 你的部署环境或运维任务 | 操作手册 |
| --- | --- |
| 为自己的业务项目编写 Dockerfile 并构建生产镜像 | [打包自有应用](../deploy/README.md#打包自有应用) |
| 使用 Docker Compose 部署（提供单机 `n1`、反代 `nginx` / `caddy`、前后台分离 `split` 及 `full-stack` 五套现成模板） | [Docker Compose 部署](../deploy/compose/README.md) |
| 在 Linux / AWS EC2 云主机上用 systemd 守护进程与内网多机组建集群 | [EC2 部署](../deploy/ec2/README.md) |
| 部署到 Kubernetes 集群（含 Ingress、Gateway API 路由配置与滚动升级回滚策略） | [Kubernetes 部署](../deploy/k8s/README.md) |
| 采集 `/metrics` Prometheus 指标、导出 OpenTelemetry 链路、导入 Grafana 看板与告警规则 | [可观测性配置](../deploy/observability/README.md) |
| 查看 kxed 官网演示站自身的容器托管配置（仅供演示站参考） | [Cloudflare Containers](../deploy/cloudflare/README.md) |

## 上线与扩容核对清单

首次上线生产环境或准备将单节点扩展为多节点集群前，请按顺序核对以下四项：

1. **[部署通用规则](../deploy/README.md)**：把 `/metrics`、`/healthz`、`/readyz` 隔离到独立内部运维端口（`server.management.bind`），在启动脚本中加入 `./app config check` 预检，并确认发版是否涉及需整批停机替换的协议变更。
2. **[横向扩容指南](SCALING.md)**：从 1 个节点扩到多节点前，将 Session、Cache、限流与后台任务存储从单机内存/本地 SQLite 切换为共享 Redis 或 SQL 数据库，并按「节点数 × 单机连接池上限」核算数据库最大连接数。
3. **[故障与恢复场景](RELIABILITY.md)**：了解节点崩溃（SIGKILL）、进程卡顿、网络分区、慢盘与数据库闪断时框架的自动接管与幂等保护边界。
4. **[实测性能与容量基线](PERFORMANCE.md)**：参考各协议、后台任务与长连接的实测吞吐量、延迟分位数及单连接内存占用，合理规划机器规格与 [容量上限](LIMITS.md)。

线上遇到进程启动报错退出、`/readyz` 持续返回 503 或客户端收到特定错误码时，直接按现象查阅 [常见问题排查表](guide/troubleshooting.md)。
