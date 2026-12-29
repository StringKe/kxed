# xtask 命令

在仓库根目录执行 `cargo xtask <子命令>`。新环境先运行 `cargo xtask doctor`。按目标选择[推送前快检](#推送前快检)、[完整门禁](#1-日常门禁静态审计与发布检查)、[真实服务](#2-本地测试服务fuzz基准与虚拟机)或[部署验证](#3-集群冒烟故障注入与部署验证)。

```bash
cargo xtask help
cargo xtask ci-fast --list
cargo xtask gate --list
cargo xtask release --list
```

## 推送前快检

首次检出运行 `cargo xtask hooks install`。用 `cargo xtask hooks status` 确认 `core.hooksPath` 指向 `.githooks`。同一仓库的多个 worktree 共用这项配置，各自运行检出目录中的钩子。

提交时，[提交钩子](../../.githooks/pre-commit)从 Git 暂存区读取改动的 Rust 源文件和对应的 `Cargo.toml`，按 edition 分批执行 `rustfmt --check`。只暂存部分改动时，检查只看暂存内容，不读取未暂存的子模块。删除文件或只改 `third_party/` 和非 Rust 文件时，钩子不启动 Rust 工具。格式有误时，修正提示中的文件并重新暂存。

[推送钩子](../../.githooks/pre-push)读取每个远端引用的新旧提交。推往 `main` 的提交必须是当前 `HEAD`。其他分支采用相同的检查范围。

| 待推内容 | 本地检查 |
| --- | --- |
| 只删除引用 | 直接返回 |
| 所有更新均从已知基线快进到当前 `HEAD`，每次变更仅涉及普通、不可执行的 `*.md` 或 `docs/design/` 下的 `*.pen` | `cargo xtask docs-check --strict-prose` |
| 其他更新 | [按 edition 检查改动的 Rust 文件](../../.githooks/rustfmt.sh)，再[检查直接改动的包](../../.githooks/check-crates.sh)。包含 `crates/livecell/web/` 时，编译前先在该目录运行 `vp check` 和 axe 与焦点用例（`vp test run` 按文件名筛选，需要本机有 Chrome）。最后运行 `cargo xtask code-shape` |

例如只改 `crates/core/src/lib.rs`，钩子只选择 `kxed-core`。要单独复现这次编译检查，运行以下命令。

```bash
cargo check --locked --all-features --manifest-path crates/core/Cargo.toml
```

Cargo 开启该包的全部特性，检查库和二进制目标，按需编译依赖。改到包清单、独立测试文件、包内示例或基准时，钩子给该包加上 `--all-targets`。钩子按测试路径和父模块中的 `#[cfg(test)]` 声明识别独立测试文件。普通源码中的内联测试随[定向行为测试](../../tests/README.md#选择定向测试)和远端 CI 验证。编译检查不运行测试。使用该包的其他成员由远端 CI 验证。

- 钩子比较远端旧提交和待推版本的最终差异。删除文件会检查原包。跨包移动会检查两端仍存在的包。嵌套包按最近的清单归属，改动包内的样式、模板和其他资源也会触发检查。同一版本的每个包只检查一次。
- 客户端使用各自的包清单。fuzz 使用其指定的 nightly 检查二进制和测试目标。`tests/repo/fixtures/` 是打包消费者模板，只查改动的 Rust 文件格式。`third_party/` 不直接运行格式化或全特性编译。
- 改动工作区清单、锁文件或根工具链配置，或删除成员清单时，运行 `cargo metadata --locked --format-version 1` 核对对应工作区。改动第三方补丁也会校验根工作区。若已检查同一工作区的成员，直接复用 Cargo 的清单和依赖解析。
- 推送新分支时，按远端名称或推送地址找到远端的 `main` 跟踪分支，与共同祖先比较。找不到时改用本地 `main`。首次推送 `main` 或新分支没有共同基线时，钩子会提示按新增文件检查。已有远端分支的旧提交在本地缺失时，先 `git fetch` 再重试。
- 前端检查使用当前工作区 `crates/livecell/web/node_modules` 里的工具。没有安装依赖时中止推送并提示运行 `npm ci`。前端测试和重新打包比对只在远端 CI 与完整门禁中运行。
- 工作区另有改动时，代码检查从待推提交生成临时副本，不改动暂存区和工作文件。格式或编译失败会中止推送。修正后重新提交并推送。

普通包的编译检查使用 `target/push-check`，纯文档检查使用 `target/docs-check`，避开日常构建锁。已设 `CARGO_TARGET_DIR` 时使用该目录下同名的子目录。首次运行需要编译依赖，后续推送复用 Cargo 的构建产物。

纯文档检查要求所有更新都指向当前 `HEAD`。改了教程或示例时，按[写作手册](../../docs/maintainers/WRITING.md#验证)验证可执行内容。

## 在本地复现远端 CI

[CI Fast](../../.github/workflows/ci-fast.yml) 与本地 `cargo xtask ci-fast` 使用[相同的检查定义](src/ci_fast/mod.rs)。提交和推送时无需运行整套检查。

| 范围 | 命令 | 依次执行 |
| --- | --- | --- |
| 快速检查 | `cargo xtask ci-fast --group gates` | `fmt`、`xtask-test`、`code-shape`、`manifest-check`、`docs-check`、`procedure-integration` |
| Clippy | `cargo xtask ci-fast --group lint` | `clippy` 全特性、`clippy-default` 默认特性、`clippy-backends` 按包[单独启用各项特性](src/gate/backend_clippy.rs) |
| Redis 多进程 | `cargo xtask ci-redis --url redis://127.0.0.1:6379/0` | `task-redis-process`、`task-redis-cron-process`、`task-redis-control`、`cache-redis`、`outbox-redis-wakeup`、`redis-broadcast`、`cli-exclusive-redis`、`durable-event-redis`（合入 `role_split_processes` 后自动附加 `role-split-redis`），见[套件定义](src/ci_redis/mod.rs) |

`ci-fast`、`gate` 和 `release` 都支持 `--list`、`--only <step>` 与 `--from <step>`。失败后沿用原命令和步骤名。例如 `cargo xtask ci-fast --from docs-check`。只定位一项用 `--only`。`gate --list` 缩进显示并行组内的子步骤。指定子步骤时，`--only` 只跑该项，`--from` 则从所在组开头续跑。

## 命令

### 1. 日常门禁、静态审计与发布检查

| 子命令 | 作用 |
| --- | --- |
| `gate [--from <step> \| --only <step> \| --list]` | 按固定顺序执行全套日常门禁，首个失败即停并支持 `--from` 断点续跑 |
| `release [--from <step> \| --only <step> \| --list]` | 发布前检查：打包消费者、许可证、rustdoc、Compose/部署静态校验、模板构建、kind 运行时与 `perf-smoke` |
| `verify-all [--only <phase>] [--skip <phase>]... [--sql ..] [--kv ..] [--fuzz-seconds <n>] [--allow-dirty]` | 全量收尾与定时验证入口，顺序跑完九大阶段并输出报告至 `docs/verification/` |
| `doctor [--for gate\|release\|fuzz\|services]...` | 检查本机前置工具与冒烟端口占用，给出缺失项安装命令 |
| `code-shape` | 核对[文件和注释上限](../../tests/repo/README.md)、模块布局、测试期限、请求上下文、SQL 隔离、CSS token 与 SolidJS v2 约束 |
| `manifest-check` | 核对工作区依赖继承、Cargo 依赖方向、`procedure-host` 使用范围、主包导出、配置段和插件迁移 |
| `docs-check [--strict-prose]` | 核对链接锚点、目录、示例、配置键、指标、错误码和命名。附加 `--strict-prose` 才检查重复内容与段落长度，见[文档维护](../../CONTRIBUTING.md#文档维护) |
| `config-check <package> [--env <environment>]` | 构建目标包并在其目录执行离线 `config check` 预检，透传退出码 |
| `guide-check [--only <guide path>]...` | 将全部编号教程与两篇组件教程重建为独立工程编译，并启动进程核对验证块输出 |
| `package` | 打包所有可发布 crate，在独立工作区编译并运行[外部消费者](../../tests/repo/README.md) |
| `publish-plan` | 输出可发布包及依赖顺序，校验版本号与发布阶段 |
| `bump-version <版本或 --next-alpha> [--dry-run] [--no-lock]` | 修改 `0.0.N-alpha` 版本及相关文件，默认同步锁文件并检查清单。`--dry-run` 只列出拟改动的路径，`--no-lock` 跳过锁文件同步和后续清单检查 |
| `publish <--alpha\|--beta\|--stable\|--stage <stage>> [--dry-run] [--from-layer <n>] [--only <crate>] [--tag <tag>]` | 显式选择阶段，须与版本和 `KXED_RELEASE_STAGE_GATE` 一致。省略 `--dry-run` 会执行实际发布，见[发布检查范围](#发布检查范围) |
| `readme-consumer --out <dir> [--crates-io] [--edition <year>]` | 提取根 README 快速开始生成外部独立工程，验证零补丁下的离线打包或线上 crates.io 安装与启动 |

验证单篇教程可用 `cargo xtask guide-check --only docs/guide/12-events.md`。可重复传 `--only`。它会按章节还原工程，离线编译中间状态，遇到验证块时运行命令并比较输出，含测试时另跑测试。缺依赖缓存时先补齐构建环境，不能用链接检查替代编译。

`verify-all` 的[九个阶段](src/verify_all/mod.rs)依次为 `gate`、`release`、`bench`、`deploy`、`services-up`、`rounds`、`fuzz`、`reliability` 和 `readme-consumer`。`--only` 与 `--skip` 互斥。`--sql` 和 `--kv` 可用逗号分隔多个后端。默认要求工作区干净，`--allow-dirty` 会在记录中注明未提交改动。

执行中查看 `target/verify-all/`。完成后报告保存在本机的 `docs/verification/`，有 `FAIL` 或 `UNKNOWN` 时命令以非零状态退出。仅选 `rounds` 不会自动执行 `services-up`。

### 2. 本地测试服务、Fuzz、基准与虚拟机

| 子命令 | 作用 |
| --- | --- |
| `services env [--sql pg\|mysql\|tidb] [--kv redis\|valkey] [--s3 rustfs] [--bench ..]` | 从根 `.env` 生成连接本地 `compose.yaml` 测试服务的环境变量 `export` 语句 |
| `services rounds [--sql ..] [--kv ..] [--s3 ..] [--only <round> \| --affected <rev>] [--list]` | 真实数据库、KV、检索引擎与对象存储集成测试轮次的统一运行入口 |
| `services floor --backend <backend> --version <tag> [--only <round>]` | 在独立 `kxed-floor` Compose 项目中拉起指定基线版本镜像，实测最低支持版本下限 |
| `fuzz <list\|lock\|check\|run\|replay\|cmin>` | 管理独立 nightly 工作区的锁文件、目标编译与[回归样本回放](../../fuzz/README.md#命令) |
| `perf-smoke [--one-vcpu \| --icount ...]` | 运行本机同轮比值冒烟、单核 Linux 容器冒烟或 Cachegrind 每请求指令计数守卫 |
| `bench-compare <baseline.json> <current.json> [--tolerance <0.01..=0.50>]` | 离线比对两份基准测试 JSON 记录并判定回退 |
| `vm <up\|provision\|down\|destroy\|status\|clock\|build\|push\|run ...\|ssh ...\|qmp ...>` | 在 Apple Silicon 上管理四台 HVF QEMU Debian 虚拟机，提供多内核 SSH 放置、网络分区与 QMP 整机暂停环境 |

`services rounds --list` 列出所有轮次与适用后端，标有 `(--only)` 的轮次不随普通后端选择自动运行。`--affected <rev>` 比较该版本与当前工作区，包含未提交和未忽略的新文件。文件名含空格、中文或换行时仍按原路径选轮次。跨目录改名同时检查原路径和新路径。`--affected` 和 `--only` 互斥。两者未指定后端时都只选每轮的首个后端。多种后端的验证须分别覆盖。

```bash
cargo xtask services rounds --affected HEAD --list
cargo xtask services rounds --sql pg --only task-sql
```

第二条命令需要已启动的[本地测试服务](../../CONTRIBUTING.md#本地测试服务)。`services env` 会打印包含凭据的导出语句，调试时只在专用子 shell 里使用，不把输出附在验证报告里。

### 3. 集群冒烟、故障注入与部署验证

| 子命令 | 作用 |
| --- | --- |
| `reliability [--only <step>] [--list]` | 聚合运行全套多进程与内核级故障注入场景，输出 `PASS`、`FAIL` 或 `UNKNOWN` 汇总 |
| `protocol-smoke [options]` / `full-backend-token [--jwt-key-file <path>] [--user <subject>]` | 连接已运行的 `full-backend` 检查协议与鉴权。前者必传 `--jwt-key-file`、`--http-port`、`--tcp-port` 和 `--udp-port`，其余参数见 `cargo xtask protocol-smoke --help`。后者供本地示例签发测试 JWT |
| `default-process-smoke` / `fabric-failure-smoke` | 验证零环境单进程启停与预检；验证注入 Fabric 内部任务故障后进程自动停机并以非零码退出 |
| `livecell-cluster-smoke` / `task-cluster-smoke` | 双进程验证 Livecell 跨节点代理与 SIGKILL 重挂；验证共享库 Task 控制、亲和转发、接管与 Cron 延续 |
| `shutdown-load` / `rooms-cluster` / `mixed-cluster` / `fly-cluster` | 分别驱动带负载停机与本地滚动、C2 游戏房间、C6 全能力混合故障与 C3 Fly 多租户后台故障场景 |
| `db-outage [后端]...` / `disk-full [后端]...` / `slow-disk [后端]...` / `ws-blackhole` | 前三项支持 `pg`、`mysql`、`tidb`、`redis` 和 `valkey`。磁盘两项另支持 `sqlite`，`disk-full` 还支持 `mysql-binlog`。`ws-blackhole` 检查超时回收 |
| `upgrade-mix <build <rev> \| run --base <rev> \| build-notify \| notify-history ...>` | 构建历史基线镜像，验证与 HEAD 共享存储混跑滚动升级及历史通知格式迁移 |
| `compose-contract` | 校验 `deploy/compose` 五种拓扑契约 |
| `ec2-env-contract` / `kustomize-parse <path>...` | 校验 EC2 环境预设契约；提供统一 YAML 语法解析供部署脚本复用 |
| `kustomize-contract <overlay>` / `kustomize-prepare <context>` | 前者从标准输入读取渲染后的清单，核对滚动时的 quorum 等约束。后者会在指定测试集群准备依赖资源 |
| `k8s-rolling` / `k8s-runtime [gateway\|ingress\|all]` | 在独占 kind 集群验证负载下的滚动重启与控制器互通。会重建同名集群，先核对[占用的集群名](../../tests/deploy/README.md#2-kubernetes-schema-与真实控制器验证) |

故障场景详细判据见 [故障与恢复场景](../../docs/maintainers/RELIABILITY.md#场景索引)，代码形状细则见 `.claude/rules/code-shape.md`。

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

## 工作区和构建缓存

| 命令 | 修改范围与限制 |
| --- | --- |
| `clients lock` / `clients check` | 前者从根锁派生客户端锁。后者核对共享依赖、格式、Clippy、测试与许可证，见[客户端工作区](../../clients/README.md) |
| `clients preflight <路径>` | 离线检查发布 JSON 或原生资源目录 |
| `clients tauri <package\|sign> [--dry-run]` / `clients webview <package\|sign> [--dry-run]` | 查看或运行[构建和签名计划](src/clients/package.rs)。已有 Web 产物时先预检，`--dry-run` 也会检查。宿主工程还需完成应用打包与设备验证 |
| `target-gc [--dry-run] [--keep <n>] [--keep-bins <n>] [--max-gib <n>] [--max-bytes <n>]` | 清理旧构建产物和增量缓存。普通产物默认保留 2 代，可执行产物 1 代，保留数可为 0。清理后总量仍超过 40 GiB 时继续删除。`--max-gib` 或 `--max-bytes` 修改这个上限，传 0 取消上限 |

先用 `cargo xtask target-gc --dry-run` 查看涉及的目录、条目数与预计释放空间。它会扫描主构建目录（含 loom、教程、外部消费者等子目录）、`fuzz/target`、`desktop/target` 和 `.claude/worktrees/` 下各检出的 `target`。主工作区已有调试依赖时，预览也会尝试运行 `cargo check` 识别仍在使用的产物。省略 `--dry-run` 会删除文件，避免与其他构建并行。

## 发布检查范围

先运行 `cargo xtask publish-plan` 查看当前版本和依赖分层。分层随包间依赖计算，恢复发布时用实际计划中的层号。默认发布阶段是 `alpha`，预演用 `cargo xtask publish --alpha --dry-run`。预演会打包所有可发布包并逐个检查 10 MiB 归档上限，即使选择了 `--only` 或 `--from-layer` 也检查全部包。

实际上传时 `--only` 只选一个包，否则从 `--from-layer` 起按依赖关系发布。`--max-runtime-minutes` 和 `--max-new-crates` 限制单次任务，`--start-after-epoch` 与 `--github-output` 供工作流安排续跑。阶段、标签和参数见[发布实现](src/publish/mod.rs)。

## 在门禁里的位置

修改源码、可执行配置或 `xtask` 自身后，交付前运行 `cargo test --locked -p xtask`、`cargo xtask code-shape` 和受影响的用例。发版前的完整门禁顺序见[贡献指南](../../CONTRIBUTING.md#本地门禁)。
