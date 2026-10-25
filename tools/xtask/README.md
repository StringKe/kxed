# xtask

kxed 的仓库自动化 binary。所有命令经 `cargo xtask <command>` 调用，不单独安装。

```bash
cargo xtask help
```

## 命令

| 命令 | 作用 |
|---|---|
| `gate [--from <step> \| --only <step> \| --list]` | 按固定顺序执行完整门禁，在失败处停止并支持续跑；`examples-and-guides` 与 `cluster-smokes` 两步并发运行各自的子步骤并汇总全部失败，`--list` 缩进列出子步骤，`--only <子步骤>` 单独运行它，`--from <子步骤>` 从所在的并发步开始 |
| `release [--from <step> \| --only <step> \| --list]` | 发布前检查：package、license、rustdoc、compose、deploy-static、perf-smoke，不进日常 gate |
| `verify-all [--only <phase>] [--skip <phase>]... [--sql ..] [--kv ..] [--fuzz-seconds <n>] [--allow-dirty]` | 收尾与定时运行入口：gate、release、部署 smoke（deploy）、测试服务、真实库轮次、fuzz、reliability 与 readme-consumer 依次各跑一遍，不在首个失败处停止，结果按 revision 写进 `docs/verification/`，有 FAIL 或 UNKNOWN 时非零退出；工作区不干净时拒绝运行 |
| `doctor [--for gate\|release\|fuzz\|services]...` | 检查前置工具与 smoke 端口，缺什么一次报全并给出安装命令；工具清单与贡献指南「前置工具」表一致，由 `docs-check` 核对 |
| `code-shape` | 形状门禁：扫 Git 已跟踪且未忽略的代码文件，单文件超过 350 物理行或连续注释块超过 3 行即失败 |
| `manifest-check` | 根 `[workspace.dependencies]` 登记了的依赖，成员必须写 `workspace = true` 继承 |
| `docs-check` | 文档门禁，每条约定对应 `src/docs_check/` 下的一个规则模块，约定、模块与判定的完整索引见 [贡献指南](../../CONTRIBUTING.md#文档维护) |
| `config-check <package> [--env <environment>]` | 构建目标 binary 后在 package 根目录运行 `<binary> config check`，只校验配置不启动，`--env` 以 `KXED_ENV` 传入，退出码 0 或 78 原样透传；依赖配置的业务值用 `App::provide_with` 注入，预检与 `start` 执行同一个闭包，错误进报告的 `error:` 行 |
| `perf-smoke` | 本机 release 构建上的短时性能冒烟，按同一轮比值对照宽松上限，判据见 [BENCH 第 3.10 节](../../docs/BENCH.md#310-perf-smoke) |
| `fuzz <list\|lock\|check\|run\|replay\|cmin>` | fuzz workspace 的锁派生、锁核对、编译检查与运行，见 [贡献指南](../../CONTRIBUTING.md#fuzz) |
| `reliability [--only <step>] [--list]` | 发布前在 Linux root 运行的多进程可靠性场景聚合，缺条件记 UNKNOWN 并非零退出 |
| `compose-contract` | 校验 `deploy/compose` 的五种拓扑：`n1`、`nginx`、`caddy`、`split`、`full-stack` |
| `compose-secrets <split\|full-stack>` | 为指定本地 Compose 拓扑准备配置与 secret |
| `services env [--sql pg\|mysql\|tidb] [--kv redis\|valkey] [--s3 rustfs] [--bench pg\|mysql\|redis\|valkey]` | 从根 `.env` 读口令，输出连接仓库根 `compose.yaml` 本地测试服务的 `export` 行，只在手工调试单个用例时使用 |
| `services rounds [--sql pg\|mysql\|tidb] [--kv redis\|valkey] [--s3 rustfs] [--only <round> \| --affected <rev>] [--list]` | 真实库轮次的统一入口，每轮自己生成变量再运行，`--affected` 按改动路径选轮次，轮次表见 [贡献指南](../../CONTRIBUTING.md#本地测试服务) |
| `bench-compare <baseline.json> <current.json> [--tolerance <0.01..=0.50>]` | 比较两份 benchmark 记录 |
| `package` | 打包产品 crate，并在仓库外编译和运行 facade、直接 crate、Plugin 与 Fly 消费者 |
| `readme-consumer --rev <commit> --out <dir> [--patch-guard] [--edition <year>]` | 按根 README「快速开始」在仓库外生成 git 依赖工程，构建、启动并确认 `GET /` 返回 200；verify-all 的 `readme-consumer` 阶段以已推送的 HEAD 运行它；`--patch-guard` 给工程加 `task-postgres`，证明不带「依赖补丁」的补丁表时编译失败、带上后编译通过；`--edition` 把工程 manifest 的 edition 改写为指定年份 |
| `guide-check [--only <guide path>]...` | 把 `docs/guide/NN-*.md` 每一篇、`docs/FLY-GUIDE.md` 与 `docs/LIVECELL-COMPONENT.md` 按固定句式各自重建成独立工程到 `target/guide-check/<name>`，`kxed` 改为本仓库 path 依赖后构建，并运行带 `run`、`exec` 标记的验证命令比对预期输出；分篇编号必须连续，各篇 `[package] name` 不能重复；`--only` 可重复给出，只验所列教程；句式与报错规则见 [贡献指南](../../CONTRIBUTING.md#本地门禁) |
| `protocol-smoke [options]` | 作为 client 连接已运行的 full-backend 端点（`--http-port`、`--tcp-port`、`--udp-port` 必填），执行 HTTP、WebSocket、业务 TCP、业务 UDP、Task、MapReduce、Cron 与 Event 的 round-trip；不启动被测进程 |
| `full-backend-token [--jwt-key-file <path>] [--user <subject>]` | 签发 full-backend 示例使用的 JWT；不传 `--user` 时签发 operator token，不传 `--jwt-key-file` 时使用本地示例密钥 |
| `default-process-smoke` | 默认 assembly 的单进程启动到退出验证 |
| `livecell-cluster-smoke` | livecell 多进程验证，覆盖跨节点转发与重挂 |
| `task-cluster-smoke` | 共享数据库上的 Task 与 Cron 控制、转发执行的检查点与推迟、执行者故障接管和计划延续 |
| `fabric-failure-smoke` | 以 `fabric-failure` feature 构建 `kxed-smoke`，注入一次 Fabric 自有 task 失败，要求进程自行以非零码退出且日志带失败来源与原因 |
| `shutdown-load` | full-backend 在持续 HTTP、WebSocket 与在途持久 Task 下收到 SIGTERM 的退出，以及 3 副本逐个摘除、SIGTERM、同端口替换的本地滚动发布 |
| `upgrade-mix build <rev> \| upgrade-mix run --base <rev> [--backend sqlite]` | build 在临时 git worktree 里检出该 revision，按它自己的 `examples/full-backend/Dockerfile` 构建 `kxed-upgrade-mix:<12 位哈希>`（LABEL 相符时跳过）；run 让基线与 HEAD 的三个容器在自建网络 `172.31.97.0/24` 上共用 named volume 里的 SQLite Task 库，`HELLO_VERSION` 与 Task `ENVELOPE_FORMAT` 都相同时逐台替换；Hello 不同时要求 HEAD 进程被 Hello 拒绝后整批替换；信封格式不同时先让在途 Task 跑完再整批替换 |
| `rooms-cluster` | 游戏房间场景：N=1 与 N=3 真实 full-backend 上的 tick、结算 Task 亲和，以及 owner SIGSTOP、SIGCONT、SIGKILL 后不重复入账 |
| `mixed-cluster` | 全能力混合负载下逐一 SIGSTOP 与 SIGKILL 每个进程，检查 Task、Event、跨进程 push、TCP、UDP 与房间的恢复 |
| `fly-cluster` | Fly 多租户后台：登录、TOTP、CRUD、行级授权、跨节点转发与 WebSocket 重挂，以及 SIGSTOP、SIGKILL 下的幂等 |
| `db-outage [pg\|mysql\|tidb\|redis\|valkey]...` | 数据源 stop、pause 与黑洞下的有界失败、readiness 翻转与无重启恢复；不传参数时跑全部格子 |
| `disk-full [sqlite\|pg\|mysql\|mysql-binlog\|tidb\|redis\|valkey]...` | 单进程 full-backend 的 Task 存储所在卷写满时的有界失败与恢复；`sqlite` 在 Linux 挂 16 MiB tmpfs（非 root 时用 `sudo -n`），macOS 建 16 MiB RAM disk，其余后端起数据目录挂限容量 tmpfs 的专用容器；`mysql-binlog` 与 `tidb`（PD、TiKV、TiDB 三个容器）的写入等空间，由 admission 期限截断，判据见 [RELIABILITY 的 C5b](../../docs/RELIABILITY.md#c5b-磁盘写满)；不传参数时跑全部后端 |
| `slow-disk` | N=1 与 N=3 下 SQLite Task 所在 loop ext4 卷周期 fsfreeze 时的有界失败与恢复；只在 Linux root 下运行，其余环境跳过 |
| `ec2-env-contract` | 校验 `deploy/ec2` 的环境变量契约 |
| `kustomize-contract <overlay>` | 校验 `deploy/k8s` 指定 overlay 渲染结果 |
| `kustomize-prepare <context>` | 准备指定集群 context 的运行验证，使用边界见部署测试指南 |
| `k8s-rolling` | 构建 full-backend image，建独占的 kind 集群 `kxed-rolling` 部署 `deploy/k8s/app`，宿主经 NodePort 持续发请求与持久 Task 时执行 `rollout restart`，判定流量、Task、旧 Pod 退出码与终止时长、endpoint 摘除时延，结束删除集群；需要 docker、kind、kubectl，不在 gate 里 |
| `kustomize-parse <path>...` | 解析 YAML 并报告语法错误，供其他门禁复用 |

六个场景命令的负载与判定见 [故障与恢复场景](../../docs/RELIABILITY.md#场景索引) 的场景表（C2 房间、C6 混合、C3 Fly、C4 断连、C5b 写满、C5 慢盘）。

`code-shape` 的扫描范围与限额见 `.claude/rules/code-shape.md`（源文件 `.stdai/standards/rules/code-shape.md`）。

## fly-cluster

被测应用是 [`examples/fly-tenant`](../../examples/fly-tenant/README.md)，只在 POSIX 上运行：

```bash
cargo xtask fly-cluster host
KXED_FLY_CLUSTER_NETFILTER_IMAGE=kxed-test-netfilter:local cargo xtask fly-cluster partition
```

- `host` 自己构建二进制，先后以 N=1 与 N=3 拉起真实进程，逐行输出 `C3 N=1 ...` 与 `C3 N=3 ...`，全部通过后输出 `PASS: fly-cluster host`。
- `partition` 在 Linux 容器里构建并以三个容器运行，切断 page owner 与其他进程之间的 Fabric，需要 Docker 与 `docker compose --profile tools build netfilter` 构建的镜像，通过后输出 `PASS: fly-cluster partition`；首次构建较慢时先单独运行 `cargo xtask fly-cluster linux-build`。
- 不带参数时两段依次运行；没有设置 `KXED_FLY_CLUSTER_NETFILTER_IMAGE` 时分区段记 UNKNOWN，输出 `PASS: fly-cluster host; UNKNOWN: <原因>`。

`upgrade-mix` 逐台替换时另用 fly-tenant 的 `Dockerfile` 为基线与 HEAD 各构建一个 image，做 cookie 登录与 Livecell 转发的新旧版本混跑，判据见 [RELIABILITY 的新旧版本混跑](../../docs/RELIABILITY.md#停机滚动发布与新旧版本混跑)。

## 在门禁里的位置

`cargo test --locked -p xtask` 与 `cargo xtask code-shape` 是任何代码或可执行配置改动前的最低要求。完整门禁顺序见 [贡献指南](../../CONTRIBUTING.md#本地门禁)。

xtask 自身的改动同样受这两道门禁约束。
