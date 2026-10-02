# xtask

kxed 的仓库自动化 binary。所有命令经 `cargo xtask <command>` 调用，不单独安装。

```bash
cargo xtask help
```

## 命令

| 命令 | 作用 |
|---|---|
| `gate [--from <step> \| --only <step> \| --list]` | 按固定顺序执行完整门禁，在失败处停止并支持续跑；`examples-and-guides` 与 `cluster-smokes` 两步并发运行各自的子步骤并汇总全部失败，`--list` 缩进列出子步骤，`--only <子步骤>` 单独运行它，`--from <子步骤>` 从所在的并发步开始 |
| `code-shape` | 形状门禁：扫 Git 已跟踪且未忽略的代码文件，单文件超过 350 物理行或连续注释块超过 3 行即失败 |
| `compose-contract` | 校验 `deploy/compose` 的五种拓扑：`n1`、`nginx`、`caddy`、`split`、`full-stack` |
| `compose-secrets <split\|full-stack>` | 为指定本地 Compose 拓扑准备配置与 secret |
| `services env [--sql pg\|mysql\|tidb] [--kv redis\|valkey] [--bench pg\|mysql\|redis\|valkey]` | 从根 `.env` 读口令，输出连接仓库根 `compose.yaml` 本地测试服务的 `export` 行，用法与轮次见 [贡献指南](../../CONTRIBUTING.md#本地测试服务) |
| `package` | 打包产品 crate，并在仓库外编译和运行 facade、直接 crate、Plugin 与 Fly 消费者 |
| `guide-check` | 按固定句式从 `docs/GUIDE.md` 与 `docs/FLY-GUIDE.md` 重建独立工程到 `target/guide-check/<guide>`，`kxed` 改为本仓库 path 依赖后 `cargo check --offline`；句式与报错规则见 [贡献指南](../../CONTRIBUTING.md#本地门禁) |
| `protocol-smoke [options]` | 作为 client 连接已运行的 full-backend 端点（`--http-port`、`--tcp-port`、`--udp-port` 必填），执行 HTTP、WebSocket、业务 TCP、业务 UDP、Task、MapReduce、Cron 与 Event 的 round-trip；不启动被测进程 |
| `full-backend-token [--jwt-key-file <path>] [--user <subject>]` | 签发 full-backend 示例使用的 JWT；不传 `--user` 时签发 operator token，不传 `--jwt-key-file` 时使用本地示例密钥 |
| `default-process-smoke` | 默认 assembly 的单进程启动到退出验证 |
| `livecell-cluster-smoke` | livecell 多进程验证，覆盖跨节点转发与重挂 |
| `task-cluster-smoke` | 共享数据库上的 Task 与 Cron 控制、执行者故障接管和计划延续 |
| `fabric-failure-smoke` | 以 `fabric-failure` feature 构建 `kxed-smoke`，注入一次 Fabric 自有 task 失败，要求进程自行以非零码退出且日志带失败来源与原因 |
| `shutdown-load` | full-backend 在持续 HTTP、WebSocket 与在途持久 Task 下收到 SIGTERM 的退出，以及 3 副本逐个摘除、SIGTERM、同端口替换的本地滚动发布 |
| `rooms-cluster` | 游戏房间场景：N=1 与 N=3 真实 full-backend 上的 tick、结算 Task 亲和，以及 owner SIGSTOP、SIGCONT、SIGKILL 后不重复入账 |
| `mixed-cluster` | 全能力混合负载下逐一 SIGSTOP 与 SIGKILL 每个进程，检查 Task、Event、跨进程 push、TCP、UDP 与房间的恢复 |
| `fly-cluster` | Fly 多租户后台：登录、TOTP、CRUD、行级授权、跨节点转发与 WebSocket 重挂，以及 SIGSTOP、SIGKILL 下的幂等 |
| `db-outage [postgres\|mysql\|tidb\|redis\|valkey]...` | 数据源 stop、pause 与黑洞下的有界失败、readiness 翻转与无重启恢复；不传参数时跑全部格子 |
| `disk-full` | 单进程 full-backend 的 SQLite Task 卷写满时的有界失败与恢复；Linux 挂 16 MiB tmpfs（非 root 时用 `sudo -n`），macOS 建 16 MiB RAM disk |
| `slow-disk` | N=1 与 N=3 下 SQLite Task 所在 loop ext4 卷周期 fsfreeze 时的有界失败与恢复；只在 Linux root 下运行，其余环境跳过 |
| `ec2-env-contract` | 校验 `deploy/ec2` 的环境变量契约 |
| `kustomize-contract <overlay>` | 校验 `deploy/k8s` 指定 overlay 渲染结果 |
| `k8s-runtime-prepare <context>` | 准备指定集群 context 的运行验证，使用边界见部署测试指南 |
| `k8s-rolling` | 构建 full-backend image，建独占的 kind 集群 `kxed-rolling` 部署 `deploy/k8s/app`，宿主经 NodePort 持续发请求与持久 Task 时执行 `rollout restart`，判定流量、Task、旧 Pod 退出码与终止时长、endpoint 摘除时延，结束删除集群；需要 docker、kind、kubectl，不在 gate 里 |
| `yaml-parse <path>...` | 解析 YAML 并报告语法错误，供其他门禁复用 |

六个场景命令的负载与判定见 [性能与容量验收](../../docs/BENCH.md) 的场景表（C2 房间、C6 混合、C3 Fly、C4 断连、C5b 写满、C5 慢盘）。

`code-shape` 覆盖源码与 Cargo、YAML、JSON、Dockerfile 等可执行配置。Markdown、lockfile 和生成目录不计入。

## 在门禁里的位置

`cargo test --locked -p xtask` 与 `cargo xtask code-shape` 是任何代码或可执行配置改动前的最低要求。完整门禁顺序见 [贡献指南](../../CONTRIBUTING.md#本地门禁)。

xtask 自身的改动同样受这两道门禁约束。
