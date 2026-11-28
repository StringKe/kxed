# xtask

`xtask` 是全 Rust 实现的仓库门禁、契约审计、测试服务与集群故障注入驱动入口，统一通过 `cargo xtask <command>` 调用，不依赖外部脚本语言解释器。

```bash
cargo xtask help
```

## 命令

### 1. 日常门禁、静态审计与发布检查

| 子命令 | 作用 |
| --- | --- |
| `gate [--from <step> \| --only <step> \| --list]` | 按固定顺序执行全套日常门禁，首个失败即停并支持 `--from` 断点续跑 |
| `release [--from <step> \| --only <step> \| --list]` | 发布前检查：打包消费者、许可证、rustdoc、Compose/部署静态校验、模板构建、kind 运行时与 `perf-smoke` |
| `verify-all [--only <phase>] [--skip <phase>]... [--sql ..] [--kv ..] [--fuzz-seconds <n>] [--allow-dirty]` | 全量收尾与定时验证入口，顺序跑完九大阶段并输出报告至 `docs/verification/` |
| `doctor [--for gate\|release\|fuzz\|services\|cloudflare]...` | 检查本机前置工具与冒烟端口占用，给出缺失项安装命令 |
| `code-shape` | 审计代码物理行数（≤350 行）、注释块（≤3 行）、模块布局、测试期限、重名声明与 CSS token |
| `manifest-check` | 核对工作区依赖继承、四层 Cargo 依赖方向、`host` 特权特性与默认无补丁依赖树 |
| `docs-check` | 核对链接锚点、目录树、代码示例、配置键、指标、错误码、命名、去重与段落长度（见 [贡献指南](../../CONTRIBUTING.md#文档维护)） |
| `config-check <package> [--env <environment>]` | 构建目标包并在其目录执行离线 `config check` 预检，透传退出码 |
| `guide-check [--only <guide path>]...` | 将全部编号教程与两篇组件教程重建为独立工程编译，并启动进程核对验证块输出 |
| `package` | 打包所有可发布 crate 并在仓库外独立编译运行 `tests/repo/fixtures/` 消费者夹具 |
| `publish-plan` | 输出第 `0 -> 10` 层共 47 个可发布 crate 的拓扑发布计划，并按阶段门禁（当前锁定 `Alpha`）校验版本号规范 |
| `publish <--alpha\|--beta\|--stable\|--stage <stage>> [--dry-run] [--from-layer <0..=10>] [--only <crate>] [--tag <v0.0.x...>]` | 按拓扑顺序执行 `.crate` 打包预检或幂等发布到 crates.io（默认 `KXED_RELEASE_STAGE_GATE=alpha` 仅放行 `0.0.x-alpha`） |
| `readme-consumer --out <dir> [--crates-io] [--edition <year>]` | 提取根 README 快速开始生成外部独立工程，验证零补丁下的离线打包或线上 crates.io 安装与启动 |

### 2. 本地测试服务、Fuzz、基准与虚拟机

| 子命令 | 作用 |
| --- | --- |
| `services env [--sql pg\|mysql\|tidb] [--kv redis\|valkey] [--s3 rustfs] [--bench ..]` | 从根 `.env` 生成连接本地 `compose.yaml` 测试服务的环境变量 `export` 语句 |
| `services rounds [--sql ..] [--kv ..] [--s3 ..] [--only <round> \| --affected <rev>] [--list]` | 真实数据库、KV、检索引擎与对象存储集成测试轮次的统一运行入口 |
| `services floor --backend <backend> --version <tag> [--only <round>]` | 在独立 `kxed-floor` Compose 项目中拉起指定基线版本镜像，实测最低支持版本下限 |
| `fuzz <list\|lock\|check\|run\|replay\|cmin>` | 管理 nightly `fuzz/` 工作区的锁派生、锁与格式检查、并发模糊测试与回归样本回放 |
| `desktop <lock\|check\|example>` | 派生并审计 `desktop/` Tauri 工作区锁与代码，或在真实 wry 窗口运行三模式桌面示例 |
| `perf-smoke [--one-vcpu \| --icount ...]` | 运行本机同轮比值冒烟、单核 Linux 容器冒烟或 Cachegrind 每请求指令计数守卫 |
| `bench-compare <baseline.json> <current.json> [--tolerance <0.01..=0.50>]` | 离线比对两份基准测试 JSON 记录并判定回退 |
| `vm <up\|provision\|down\|destroy\|status\|clock\|build\|push\|run ...\|ssh ...\|qmp ...>` | 在 Apple Silicon 上管理四台 HVF QEMU Debian 虚拟机，提供多内核 SSH 放置、网络分区与 QMP 整机暂停环境 |

### 3. 集群冒烟、故障注入与部署验证

| 子命令 | 作用 |
| --- | --- |
| `reliability [--only <step>] [--list]` | 聚合运行全套多进程与内核级故障注入场景，输出 `PASS`、`FAIL` 或 `UNKNOWN` 汇总 |
| `protocol-smoke [options]` / `full-backend-token [...]` | 连接已运行的 `full-backend` 执行全协议与鉴权往返；签发测试用 operator 或普通用户 JWT |
| `default-process-smoke` / `fabric-failure-smoke` | 验证零环境单进程启停与预检；验证注入 Fabric 内部任务故障后进程自动停机并以非零码退出 |
| `livecell-cluster-smoke` / `task-cluster-smoke` | 双进程验证 Livecell 跨节点代理与 SIGKILL 重挂；验证共享库 Task 控制、亲和转发、接管与 Cron 延续 |
| `shutdown-load` / `rooms-cluster` / `mixed-cluster` / `fly-cluster` | 分别驱动带负载停机与本地滚动、C2 游戏房间、C6 全能力混合故障与 C3 Fly 多租户后台故障场景 |
| `db-outage [...]` / `disk-full [...]` / `slow-disk` / `ws-blackhole` | 分别驱动 C4 数据源断连黑洞、C5b 磁盘写满、C5 `fsfreeze` 慢盘与容器 WebSocket 双向丢包超时回收 |
| `upgrade-mix <build <rev> \| run --base <rev> \| build-notify \| notify-history ...>` | 构建历史基线镜像，验证与 HEAD 共享存储混跑滚动升级及历史通知格式迁移 |
| `compose-contract` / `compose-secrets <split\|full-stack>` | 校验 `deploy/compose` 五种拓扑并生成本地演示密钥 |
| `ec2-env-contract` / `kustomize-parse <path>...` | 校验 EC2 环境预设契约；提供统一 YAML 语法解析供部署脚本复用 |
| `kustomize-contract <overlay>` / `kustomize-prepare <context>` | 静态校验 K8s overlay（含 quorum 滚动不变量）；在目标集群准备依赖资源 |
| `k8s-rolling` / `k8s-runtime [gateway\|ingress\|all]` | 在独占 kind 集群实测持续负载下的滚动重启零断流，以及 Envoy Gateway 与 Traefik 全协议端到端互通 |
| `cloudflare <build\|deploy>` | 使用 `cargo-zigbuild` 交叉编译并部署官网与在线演示容器 |

故障场景详细判据见 [故障与恢复场景](../../docs/RELIABILITY.md#场景索引)，代码形状细则见 `.claude/rules/code-shape.md`。

## fly-cluster 与历史升级专项说明

`cargo xtask fly-cluster` 针对 [`examples/fly-tenant`](../../examples/fly-tenant/README.md) 提供三段验证子命令（首次跑容器前可先运行 `fly-cluster linux-build`）：

```bash
cargo xtask fly-cluster host
KXED_FLY_CLUSTER_NETFILTER_IMAGE=kxed-test-netfilter:local cargo xtask fly-cluster partition
KXED_FLY_CLUSTER_NETFILTER_IMAGE=kxed-test-netfilter:local cargo xtask fly-cluster notify-relay
```

| 子命令 | 运行形态与验收重点 |
| --- | --- |
| `fly-cluster host` | 本机拉起 N=1 与 N=3 进程，验证登录限流、两步验证、租户隔离、跨进程代理及 SIGSTOP/SIGTERM/SIGKILL 重挂幂等 |
| `fly-cluster partition` | 三个独立网络命名空间 Linux 容器，验证 Fabric 断网重挂下的单行写幂等 |
| `fly-cluster notify-relay` | 同上三容器环境，验证跨 `LC_VERSION` 通知帧双向安全丢弃 |
| `upgrade-mix notify-history [batch\|rolling]` | 配合 `build-notify` 构建 `HELLO_VERSION = 15` 历史镜像：验证无 guard 前缀的裸 `subject` 收件人进死信后经 `notify recipient update` + `notify dead retry` 精确补推一次，以及同协议版本滚动升级期间站内信零丢失 |

## 在门禁里的位置

修改任何源码、配置或 `xtask` 自身后，最低必跑检查为 `cargo test --locked -p xtask` 与 `cargo xtask code-shape`。提交前完整门禁顺序见 [贡献指南](../../CONTRIBUTING.md#本地门禁)。
