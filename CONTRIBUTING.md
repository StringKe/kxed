# Contributing

欢迎向 kxed 提交 Issue 与 Pull Request。kxed 当前处于 `0.0.x-alpha` 快速迭代阶段（版本号与 Alpha 发布规范见 [发布流程](docs/RELEASING.md)，安全漏洞私密报告见 [SECURITY.md](SECURITY.md)）。

> [!NOTE]
> 行为改动必须在同一提交内同步对应的合同、教程、示例、`CHANGELOG.md` 与部署资产。文档职责分工见 [文档索引](docs/README.md)；Plugin SPI 与 SDUI 扩展契约分别见 [Plugin 指南](crates/core/docs/PLUGIN.md) 与 [组件扩展指南](crates/livecell/docs/LIVECELL-COMPONENT.md)。

已写入合同的公开 API、生命周期、协议、配置、指标与部署矩阵均为当前交付面；缺少运行环境证据的项目显式标注 `UNKNOWN` 并写明影响与解除条件，严禁改写为延后交付。

## 产品边界

- **框架定位**：kxed 是标准 Rust 后端框架，不是通用 CLI 生成器或独立中间件服务；应用二进制内置的运维命令见 [运维命令教程](docs/guide/04-commands.md)。
- **可选组装层**：`kxed` facade 是官方便利组装而非强制依赖边界，应用可直接组合 `kxed-core`、`kxed-runtime`、`kxed-livecell` 与 `kxed-plugins`。
- **单实例与多实例同构**：N=1 与 N>1 运行同一份源码、二进制与公开 API，业务层不操作 `NodeId`、任务窃取或选主。
- **底座与插件启停序**：固定为 `Fabric boot -> Plugin lifecycle -> Plugin shutdown -> Fabric shutdown`。Plugin 经 `declare` 登记依赖，依次执行 `build -> start -> ready -> begin_drain -> drain -> shutdown`，其中 `begin_drain` 与 `drain` 为两轮独立逆拓扑遍历，清理子预算统一由 `PluginStop::slice` 派生。
- **唯一配置入口**：进程执行面仅由 `server.public.enabled`、`tasks.execution.enabled` 与 `tasks.scheduling.enabled` 派生；`ConfigRepository` 是唯一配置入口，不设平行的环境变量解析。

## 仓库规则

| 约束维度 | 硬性门禁规则 |
|---|---|
| 目录与锁文件 | `crates/` 为 8 个核心与聚合包（含 `runtime`、`livecell`、`plugins` 与主包 `kxed`），`third_party/` 含 4 个改名发布包与本地补丁；根 `Cargo.lock` 是唯一主锁，`fuzz/Cargo.lock` 与 `desktop/Cargo.lock` 分别用 `cargo xtask fuzz lock` 与 `cargo xtask desktop lock` 派生并同步提交 |
| 行数与注释上限 | 每个代码或配置文件最多 350 个物理行，连续注释块最多 3 行（rustdoc fenced 代码块、`third_party/`、`*/assets/vendor/` 与 `*/tests/generated/` 除外）；临近 340..=350 行时按职责拆分语义模块，严禁数字编号分片 |
| 模块与共享副本 | 禁止 `<module>.rs` 与同名目录并存，有子模块统一用 `<module>/mod.rs`；`#[path]` 仅用于多测试目标共享同名测试文件。xtask 与产品代码唯一共用的冻结检测登记在 `tools/xtask/src/code_shape/copies.rs` 并强制逐字节一致 |
| 测试期限与轮询 | `EVENT_LIMIT`、`STORAGE_SETTLE`、`UNTESTED_LEASE`、`UNTESTED_DEADLINE` 只在 `crates/core/src/testing/limits.rs` 定义一次；测试文件禁止复制常量、禁止传秒级字面量给 `Instant::now() + ..` 或裸 `timeout`/`recv_timeout`/`connect_timeout`，禁止在 `while` 条件外比较 `.elapsed()` |
| 声明重名与 CSS token | `code-shape` 静态扫描每个编译目标，拦截重复的 `#[task]` 名/别名或 `#[event]` 名；强制 Livecell/SDUI/Fly 的 CSS 只引用设计 token 且禁止无单位 token 与长度直接加减（见 [SDUI CSS token 检查](crates/livecell/docs/SDUI.md#css-token-检查)） |
| 安全 lint 与提交 | 工作区统一 `unsafe_code = "deny"` 与 `broken_intra_doc_links = "deny"`（FFI 按最小范围 `#[allow(unsafe_code)]` 并写明原因）；代码注释用简体中文只写 WHY；提交格式 `type(scope): 简体中文说明`，每个提交单独检出均须通过 `docs-check` |

## 模块所有权与阅读顺序

各目录与 crate 的职责归属见 [仓库布局](docs/LAYOUT.md)，各类合同细节的唯一主参考见 [细节归属](docs/README.md#细节归属)。

首次接手维护建议按此路径走读：[运行模型](docs/MODEL.md) -> [上手教程前四篇](docs/guide/README.md) -> [仓库布局第 1 节](docs/LAYOUT.md#1-分层和依赖方向) -> `crates/core/src/plugin` -> `crates/kxed/src/app` 与 `crates/kxed/src/assembly` -> 目标子系统合同 -> 下文[本地门禁](#本地门禁)（改门禁自身从 `tools/xtask/src/gate` 读起）。

## 文档维护

每项规则与数值只在 [细节归属](docs/README.md#细节归属) 指定的主参考写一次，其余文档只写名称与一句话用途并链接过去；产品文档不保留某次运行日志或废弃方案（性能实测统一更新至 [当前性能结果](docs/PERFORMANCE.md)）。

常见变更的同步核对清单：

- **行为或公开符号变更**：同步合同、教程、`CHANGELOG.md` 与 `docs/SPEC.md` 导出表；新概念补入 [术语表](docs/GLOSSARY.md)；删除或改名公开 API、配置键、错误码、指标时登记到 `tools/xtask/src/docs_check/renames/`。
- **新增符号命名**：先查 [命名规范](docs/NAMING.md)，合理例外同步登记到 `exceptions.rs` 与 NAMING 第 11 节。
- **教程篇幅控制**：单篇接近 400 行（不含 `demo=` 块）时按主题拆出新编号分篇，同步 `docs/guide/README.md` 与 `examples/site/config/nav.toml`。
- **新增 `docs-check` 规则**：同时接入 `steps.rs`（或 `documents.rs`）、`registry.rs`、`docs/README.md` 定位表与下表，漏任一处 `rule_tables.rs` 即失败。

`cargo xtask docs-check` 扫描全部受 Git 跟踪的 Markdown（跳过 `third_party/` 与 `.claude/worktrees/`），各规则模块职责如下：

| 约定类别 | 规则模块（`tools/xtask/src/docs_check/`） | 核对内容 |
|---|---|---|
| 链接、锚点与目录树 | `links.rs`、`slug.rs`、`layout.rs`、`doc_index.rs`、`table_columns.rs` | 相对链接与锚点可达，`LAYOUT.md` 的 `text layout` 与仓库一致，`docs/` 子文档均被索引，表格每行列数对齐 |
| 节号与外部站点链接 | `section_refs.rs`、`site_links.rs`、`published_docs.rs` | 跨文档节号引用带锚点且节号真实存在；根 README 只链固定站点入口；已发布文档不含外部框架对比名与裸 ASCII 连线图 |
| 代码路径、特性与补丁 | `code_paths.rs`、`features.rs`、`patches.rs`、`patch_retirement.rs`、`licenses.rs` | 行内文件路径与 `:行号` 有效，feature 存在，补丁表与退场状态一致，副本与 vendor 含许可证 |
| 代码示例、摘录与 curl | `snippets.rs`、`hidden_lines.rs`、`excerpts.rs`、`curl.rs`、`escape_hatch.rs` | 合同 `rust` 块接入 doctest、禁 `# ` 隐藏行、`摘自` 块与源码一致、示例受保护 curl 带认证、教程与示例不在原生协议层混写业务调用 |
| 配置键与进程内数据面 | `cluster_keys.rs`、`config_keys.rs`、`config_defaults.rs`、`process_local.rs` | 集群一致键、行内 `a.b.c` 配置键、跨表缺省值与代码 `defaults()` 一致，`SCALING.md` 进程内数据面与 `ProcessLocalSurface` 一致 |
| 指标、错误码、告警与工具 | `metrics.rs`、`codes.rs`、`sources.rs`、`alerts.rs`、`tools.rs`、`diagnostics.rs` | `kxed_*` 指标与标签在 `DESIGN` 第 18.2 节对齐源码，错误码在合同有定义，告警数与 `doctor` 工具表一致，「首行是/报」引文匹配源码或快照 |
| 公开导出、枚举与术语覆盖 | `non_exhaustive.rs`、`config_fields.rs`、`enum_tables.rs`、`prelude.rs`、`spec_modules.rs`、`glossary_coverage.rs` | `DESIGN` 的 `#[non_exhaustive]` 清单与源码一致，`SPEC`/`DESIGN`/`SDUI` 枚举表对齐，prelude 与模块表对齐，全部公开类型在 `GLOSSARY` 有条目 |
| 命令、打包、夹具与插件索引 | `command_names.rs`、`command_reserved.rs`、`releasing.rs`、`fixtures.rs`、`plugin_index.rs`、`round_commands.rs` | CLI 命令表、破坏性命令与保留名对齐源码，`RELEASING` 打包顺序拓扑正确，`tests/repo` 夹具、`crates/plugins/docs/README.md` 索引与真实库轮次命令副本对齐 |
| 旧名拦截与命名规范 | `removed_names.rs`、`code_identifiers.rs`、`naming_exceptions.rs`、`doc_names.rs`、`env_names.rs`、`config_names.rs`、`code_names.rs`、`metric_names.rs`、`command_verbs.rs` | 拦截文档、配置与代码中的已废弃旧名；核对 `NAMING` 例外表、文件名、环境变量、配置键、错误码词表、指标词形与命令末段动词 |
| 散文去重、归属、篇幅与规则表 | `repetition.rs`、`ownership.rs`、`paragraph_length.rs`、`guide_pages.rs`、`rule_globs.rs`、`rule_tables.rs` | `--strict-prose` 下检查散文连续重复与段落字数；常驻检查归属、教程结构、`.claude/rules` 路径 glob 活性与三处规则清单严格一一对应 |

此外，`markdown.rs`、`tracked.rs`、`registry.rs`、`steps.rs`、`documents.rs` 与 `rust_text.rs` 为共用的解析与调度基础设施，不单独对应业务约定。

## 测试原则

测试必须通过公开 API、编译结果、协议往返、存储状态、Prometheus 指标或进程退出码验证契约，严禁读取产品 `.rs` 源码文本断言实现。

- **插件与打包验证**：单测使用 `PluginHarness` 或 `TestApp`；跨包消费者经 `cargo xtask package` 对真实打包出的 `.crate` 归档独立解析编译；宏重命名夹具位于 `crates/macros/tests/fixtures/`。
- **新增功能配套要求**：新增配置段须覆盖优先级、脱敏与未知字段拒绝；新增 Plugin 须覆盖依赖、就绪、回滚与两轮逆序排空，有状态存储插件须按 [插件存储后端标准](crates/core/docs/PLUGIN.md#15-插件存储后端) 对齐 `memory`/`sql`/`redis`/`valkey` 四基准后端、集群预检与 facade 转发；新增不可信字节解码入口须补充 fuzz target 与初始种子。

## 前置工具

首次克隆仓库后运行 `cargo xtask doctor`（支持 `--for gate|release|fuzz|services|cloudflare` 按需检查），一次性列出缺失工具与端口冲突：

| 工具 | 用途 | 安装方式 | 缺失后果 |
|---|---|---|---|
| rustup | 全仓构建与工具链管理 | 按 [rustup.rs](https://rustup.rs/) 安装，自动按 `rust-toolchain.toml` 装配 `1.98.1` | 无法构建 |
| cargo-nextest | gate 测试与 `task-sql` 轮次 | `cargo install --locked cargo-nextest` | 对应步骤 FAIL |
| cargo-audit | gate 的 `advisory` 漏洞审计 | `cargo install --locked cargo-audit` | 该步 FAIL |
| cargo-deny | `desktop-check` 与 release `license` | `cargo install --locked cargo-deny` | 该步 FAIL |
| cargo-xwin | gate 的 `windows-check` 交叉检查 | `cargo install --locked cargo-xwin`（首次自动缓存 MSVC SDK） | 该步 FAIL |
| cargo-fuzz | `fuzz run/replay/cmin` | `cargo install cargo-fuzz --version 0.13.2 --locked` | fuzz 命令 FAIL |
| fuzz nightly | gate 的 `fuzz-check` 编译检查 | `rustup toolchain install nightly-2026-10-01 --profile minimal` | 该步 FAIL |
| vp（Vite+） | 浏览器脚本与 Vite 插件检查、单测、打包与回归 | `curl -fsSL https://vite.plus \| bash`，并在 `crates/livecell`、`crates/plugins/assets/rpc-ts/client` 与 `crates/plugins/assets/vite-plugin` 执行 `npm ci` | 该步 FAIL |
| npx | OpenAPI `redocly` 校验与 wrangler 部署 | Node.js 22.12+（随 `vp` 提供） | 该步 FAIL |
| JDK | 编译并运行生成的 Java 21 客户端样例 | JDK 21+（`javac` 与 `java` 在 PATH） | 该步 FAIL |
| curl | `rpc-targets` 抓取 `/openapi.json` | 系统自带 | 该步 FAIL |
| PHP | 检查并运行生成的 PHP 8.2 客户端样例 | PHP 8.2+（含 `curl` 与 `json` 扩展） | 该步 FAIL |
| Composer | 安装 PHP 客户端样例依赖 | Composer 2 | 该步 FAIL |
| Chrome | `LiveBrowser` 与浏览器端到端回归 | 本机 Chrome（可用 `KXED_BROWSER_CHROME` 指定路径） | 该步 FAIL |
| docker | 本地测试服务、故障注入、容器冒烟与部署校验 | Docker Desktop 或 OrbStack | 相关步骤 FAIL 或记 UNKNOWN |
| zig | `cloudflare build` Linux 交叉编译 | `mise use -g zig@0.17.1` | cloudflare 命令 FAIL |
| cargo-zigbuild | 链接 glibc 2.36 构建容器二进制 | `cargo install --locked cargo-zigbuild` | cloudflare 命令 FAIL |
| kubectl | 渲染 Kustomize 与操作 kind 集群 | 对应平台发行包 | 该步 FAIL |
| kind | `k8s-runtime` 与 `k8s-rolling` | kind v0.33+（`brew install kind`） | 该步 FAIL |
| helm | 安装 Envoy Gateway 与 Traefik 控制器 | Helm 4（`brew install helm`） | 该步 FAIL |
| openssl | 生成本地 Compose 与静态校验测试密钥 | 系统自带或包管理器安装 | 该步 FAIL |

`cluster-smokes` 默认使用 `8080/9443/9444/7900/7901` 及 `181xx`、`182xx` 端口；同机并行运行多套门禁或端口占用时设置 `KXED_SMOKE_PORT_BASE=<起始端口>` 自动顺延分配 5 组连续端口块。

## 本地门禁

仓库固定使用 Rust `1.98.1`（若全局 `mise` 覆盖了 `RUSTUP_TOOLCHAIN`，请开启 `idiomatic_version_file_enable_tools rust`）。提交前在根目录运行：

```bash
cargo xtask gate
```

`gate` 启动前自动清空残留的 `KXED_TEST_*` 环境变量，按顺序执行以下五组步骤并在首个失败处停止（续跑用 `--from <step>`，单步用 `--only <step>`，查看列表用 `--list`）：

| 阶段 | 执行步骤序列 |
|---|---|
| 1. 工具链与静态规范 | `msrv`（核对 `Cargo.toml`、`rust-toolchain.toml` 与 `rustc` 同为 `1.98.1`）-> `fmt` -> `xtask-test` -> `code-shape` -> `manifest-check` -> `docs-check` |
| 2. 供应链与跨工作区 | `advisory`（根锁、fuzz 锁与 `third-party.lock`）-> `fuzz-check` -> `desktop-check`（真窗口另跑 `cargo xtask desktop example`）-> `windows-check` -> `loom` |
| 3. Clippy 与全量单测 | `clippy`（`--all-features`）-> `clippy-default` -> `clippy-backends`（逐驱动独立检查）-> `test-build` -> `test`（`cargo nextest`）-> `doctest` |
| 4. 示例、教程与客户端 | `examples-and-guides`（含 `guide-check` 教程重建）-> `browser-check` / `browser-test` / `browser-bundle` / `browser-assets-clean` -> `vite-plugin-check` -> `rpc-targets`（TS、Java 21、PHP 8.2 与 `@redocly/cli@2.82.0` 校验 `/openapi.json`）-> `vite-emit` -> `vite-integration` |
| 5. 多进程冒烟与浏览器 | `smoke-build` -> `cluster-smokes`（`default-process-smoke`、`livecell-cluster-smoke`、`task-cluster-smoke`）-> `browser-regression`（亮暗主题、375px 视口、WCAG 2.1 AA、CSP 与 `MORPH_RATIO`） |

`guide-check` 按固定引导句式（如「新建 `P`：」「写 `P`：」「在 `P` 末尾追加 `...`：」）将每篇教程提取为 `target/guide-check/<name>` 下的独立工程编译，并按代码块标记驱动进程核对输出：

| 教程代码块标记 | `guide-check` 动作 |
|---|---|
| ```` ```bash run ```` | 按指定环境变量启动刚编译的教程二进制（同地址已有旧进程时先优雅关停） |
| ```` ```bash exec ```` | 执行验证 shell 命令（内置替代 `websocat`，`cargo run -- <cmd>` 自动替换为已构建二进制） |
| ```` ```text input ```` / ```` ```text output ```` | 向紧邻的 WebSocket 会话发送文本帧；逐行比对上一条 `exec` 的标准输出（`<n>` 匹配正整数） |
| `<!-- guide-check: stop 127.0.0.1:<port> -->` | 主动向监听该地址的教程进程发送 SIGTERM 并等待干净退出 |

改动打包元数据、许可证、rustdoc 或 `deploy/` 模板时，额外运行发布门禁 `cargo xtask release`（依次执行 `package`、`license`、`rustdoc`、`compose`、`deploy-static`、`deploy-template`、`k8s-runtime` 与 `perf-smoke`）及 `cargo xtask publish-plan`。Pull Request 与 `main` 分支推送会自动运行 GitHub Actions 工作流 `CI`（`.github/workflows/ci.yml`）；日常本地迭代先跑 `cargo check`，提交前一次性跑通完整 `gate`（18 核 Apple Silicon 增量构建约 17 分钟）。

### Fuzz

`fuzz/` 使用固定 nightly 工具链独立构建，解码逻辑变更时按需运行模糊测试：

| 命令 | 作用 |
|---|---|
| `cargo xtask fuzz list` / `lock` / `check` | 列出全部 target；从根锁派生 `fuzz/Cargo.lock`；核对锁一致性、格式与 nightly 编译 |
| `cargo xtask fuzz run [--seconds N] [--target T]...` | 校验并写出初始种子、回放历史回归样本，再并发运行 libFuzzer（默认 60s，要求每秒至少 200 次执行且零崩溃/泄漏） |
| `cargo xtask fuzz replay` / `cmin --target T` | 逐个回放 `fuzz/regressions/<target>/` 样本；最小化指定 target 的语料库 |

新增解码入口时同步登记 `fuzz/Cargo.toml`、`fuzz/src/lib.rs` 的 `TARGETS` 与 `seeds()` 并运行 `cargo xtask fuzz lock`。发布前补跑本机 `--seconds 1200` 与 Linux 容器 `--seconds 60`（自动开启 ASan），详见 [`SECURITY.md`](SECURITY.md)。

### 宏诊断快照

过程宏与 `on_unimplemented` 的编译报错快照位于四组 `tests/ui/fail*` 目录（`crates/kxed`、`crates/runtime/src/procedure` 与 `crates/plugins/src/seaorm`）。调整报错文案后用 `TRYBUILD=overwrite` 刷新快照并逐行审查 `git diff`，最后去掉变量重跑确认：

```bash
TRYBUILD=overwrite cargo test --locked -p kxed --all-features --test macro_ui
TRYBUILD=overwrite cargo test --locked -p kxed-plugins --features seaorm --test seaorm_audit_ui
```

### README consumer

`cargo xtask readme-consumer --out <外部目录> [--crates-io] [--edition <year>]` 提取根 README「快速开始」生成外部独立工程，验证零补丁下的离线 `.crate` 产物或线上 crates.io 真实安装、服务启动与 `GET / -> 200` 探活（见 [发布流程](docs/RELEASING.md)）。

## 可靠性聚合

发布前在 Linux root 环境（或 macOS OrbStack 特权容器）运行 `cargo xtask reliability`（支持 `--only <step>` 与 `--list`）；全 `PASS` 退出 0，任一步 `FAIL` 或 `UNKNOWN` 以非零码退出：

| 步骤名 | 运行前提与覆盖范围 |
|---|---|
| `freeze-linux` | Linux 环境；校验进程冻结前读取 `/proc/locks` 避开共享 SQLite 写锁的基础设施 |
| `resident-orchestrator` | 运行 R0-R14 稳态、冻结、崩溃接管、分区与滚动自排空门禁（见 [BENCH 第 3.5 节](benchmark/docs/BENCH.md#35-resident-多进程门禁)） |
| `fabric-over-limit` | 运行 33 个真实节点验证超出 32 成员上限时的放置面 fail-closed 与恢复（见 [BENCH 第 3.4 节](benchmark/docs/BENCH.md#34-多进程-fabric-门禁)） |
| `task-partition` / `task-partition-vm` | Docker 或四台 QEMU guest（`cargo xtask vm up`）下验证 Task 集群分区与数据源断网接管 T-DS |
| `vm-suspend` | 基于 QEMU QMP 暂停整台 owner 虚拟机 6s，验证对端单调钟领先检测 R15 |
| `db-outage` / `slow-disk` / `disk-full` | 覆盖 C4 五后端断连黑洞、C5 `fsfreeze` 慢盘与 C5b 数据卷写满恢复（见 [RELIABILITY](docs/RELIABILITY.md)） |
| `rooms-cluster` / `mixed-cluster` / `shutdown-load` | 覆盖 C2 游戏房间、C6 全能力混合故障与带负载 SIGTERM 及本地滚动替换 |
| `fly-cluster` / `notify-relay` / `upgrade-mix` | 覆盖 C3 多租户后台主机故障、容器分区、跨版本通知拒收与基线镜像滚动混跑 |

## 收尾验证

全量收尾与每日定时验证统一执行 `cargo xtask verify-all`，依次运行 `gate`、`release`、`bench`、`deploy`、`services-up`、`rounds`、`fuzz`、`reliability` 与 `readme-consumer` 九个阶段（支持 `--only`、`--skip`、`--sql`、`--kv`、`--fuzz-seconds` 与 `--allow-dirty`，报告写入 `docs/verification/`）。

## 本地测试服务

`#[ignore]` 真实存储集成测试与本机基准诊断共用根目录 `compose.yaml`（绑定 `127.0.0.1:25xxx`）。首次运行前将 `.env.example` 复制为 `.env` 填入随机字母数字口令（切勿让 shell 自动加载该文件）：

| 启动命令 | 暴露服务与端口 | 服务轮次 |
|---|---|---|
| `docker compose up -d --wait` | `pg`（25432）、`mysql`（25306）、`redis`（25379） | 常规 SQL、ORM、认证、缓存、会话与共享限流轮次 |
| `docker compose --profile tidb up -d` | `tidb`（25400）及建库初始化容器 | TiDB 各轮次 |
| `docker compose --profile task up --detach --wait --force-recreate --renew-anon-volumes task-redis task-valkey` | `task-redis`（25380）、`task-valkey`（25381） | `task-kv` 等会暂停或杀容器的专用 KV 轮次 |
| `docker compose --profile redis-cluster ...` / `--profile redis-sentinel ...` | 6 节点集群（25391-25396）/ 主从加 3 哨兵（25382-25386） | `redis-cluster` 与 `redis-sentinel` 拓扑故障转移轮次 |
| `docker compose --profile search up -d` / `--profile storage up -d --wait rustfs` | 五种外部检索引擎 / `rustfs` S3 存储（25900） | `search-engines` 与 `upload-s3` 轮次 |
| `docker compose --profile tools build ...` | 构建 `netfilter` 与五种 `*-faketime` 本地辅助镜像 | 黑洞网络隔离与服务端墙钟跳变测试 |

推荐直接运行 `cargo xtask services rounds`（支持 `--sql pg,mysql,tidb`、`--kv redis,valkey`、`--s3 rustfs`、`--only <round>` 与 `--affected <rev>`；测最低版本用 `services floor`）。手工单跑时先在子 shell 执行 `eval "$(cargo xtask services env ...)"` 再按下表调用。

### SQL 与 ORM 真实库轮次

| 轮次 | 后端 | 执行命令与覆盖要点 |
|---|---|---|
| `task-sql` | pg、mysql、tidb | `cargo nextest run --profile sql --locked -p kxed-runtime --all-features --run-ignored all --lib --test task_storage_sql -E '(<基础筛选>) & !(<本后端排除项>)'`，基础筛选为 `(binary(task_storage_sql) & !test(/^paused::/) & !test(/^server_clock::/) & !test(/^faults::blackholed::/) & !test(=process::worker::worker_entry)) \| (kind(lib) & test(/^task::storage::sql::transaction::tests::/))`（pg 另先起 `pg-clusters` 验证跨集群同名库拒绝） |
| `task-sql-pause` | pg、mysql、tidb | `cargo test --locked -p kxed-runtime --all-features --test task_storage_sql paused:: -- --include-ignored`（独立串行暂停容器） |
| `task-sql-clock` | pg、mysql、tidb | 同上 nextest 筛选 `binary(task_storage_sql) & test(/^server_clock::<postgres\|mysql\|tidb>::/)`（自起 faketime 容器跳变服务端墙钟） |
| `task-sql-blackhole` | pg、mysql、tidb | 同上 nextest 筛选 `binary(task_storage_sql) & test(/^faults::blackholed::/)`（自起容器注入黑洞，含 MySQL TLS 关池回归） |
| `resident-sql` | pg、mysql、tidb | `cargo test --locked -p kxed-example-resident-sql -- --ignored --test-threads=1`（验证断连、冻结与黑洞下 fence 单调与 CAS 防覆盖） |
| `seaorm` | pg、mysql、tidb | 按后端开启 `seaorm-postgres` 或 `seaorm-mysql` 特性运行 `--lib --test seaorm_audit --test seaorm_tenant`（mysql 另加 `--test seaorm_proxy_topology`，跳过子进程入口 `migration_process::holder_entry`） |
| `seaorm-replica` | pg | 重建 `replica` 主从容器后运行 `cargo test --locked -p kxed-plugins --features seaorm-postgres --test seaorm_read_replica -- --ignored` |
| `auth` / `fly` | pg、mysql、tidb | 分别运行 `kxed-plugins` 与 `kxed-livecell` 的 `--lib -- --ignored`（非 pg 加 `--skip postgres_`，覆盖跨库事务删除拦截） |
| `auth-sql-pause` / `auth-sql-blackhole` | pg、mysql、tidb | 运行 `kxed-plugins --all-features --test auth_outage_sql` 的 `paused::` 与 `blackholed::` 用例，验证 1s 超时封顶与撤销一致性 |
| `search-db` / `search-sync` | pg、mysql、tidb | 运行 `kxed-plugins --all-features --test search_integration` 的 `shared_database_contract`（含方言全文检索）与 `shared_database_sync`（tidb 跳过触发器用例） |
| `notify` / `features` / `settings` | pg、mysql、tidb | 分别运行 `kxed-plugins` 的 `--test notify_integration`、`--test features_integration` 与 `--test settings_integration` 的 `shared_database_contract -- --ignored`，验证方言迁移、并发冲突与多进程收敛 |
| `session-sql` / `plugin-stack` | pg、mysql、tidb（stack 随 pg） | 按后端特性运行 `kxed-plugins --test session_sql_shared`；`kxed-example-plugin-stack --test integration notes_schema` |

`task-sql` 按引擎特性自动排除专属用例（完整筛选逻辑见 `tools/xtask/src/services/commands.rs`）。

### KV、检索与对象存储轮次

| 轮次 | 后端 | 执行命令与覆盖要点 |
|---|---|---|
| `task-kv` | redis、valkey | 先运行 `docker compose --profile task up --detach --wait --force-recreate --renew-anon-volumes task-redis task-valkey`，再分常规批与容器故障批运行 `cargo test --locked -p kxed-runtime --features task-redis,testing --test task_storage_redis -- --include-ignored --test-threads=1 --skip process::worker_entry`，最后跑 `kxed-smoke` 跨进程控制测试 |
| `event-durable` | pg、mysql、tidb、redis、valkey | 用 nextest 分非中断与 `outage_` 两步运行 `kxed --all-features --run-ignored only --test integration` 下的 `durable_event::backends::*` |
| `cache` | redis、valkey | 依次运行 `kxed` 的 `webhook_replay::`、`cli_exclusive_redis` 与 `kxed-plugins --features cache-redis --lib --test cache_redis` |
| `session` | 随 `--sql pg` | `cargo test --locked -p kxed-plugins --features session-redis -- --ignored --skip cluster::` |
| `redis` | 随 `--sql pg`、`--kv valkey` | 运行 `kxed-plugins --all-features --test redis_real_server`，黑洞换连用例单独串行执行 |
| `security-shared` | 随 `--sql pg`、`--kv valkey` | 运行 `kxed-plugins --features security-redis --lib -- --ignored shared processes_share_one_handler_counter_in_redis`（含墙钟跳变用例） |
| `redis-cluster` / `redis-sentinel` | `--only` 或 `verify-all` | 重建对应集群或哨兵拓扑后，依次运行 `kxed-plugins` 的 `--test redis_topology`、`--test cache_topology`、`--test security_topology`（cluster 另含 `--test session_topology`）故障切换与分区用例 |
| `search-engines` | pg、mysql、tidb（`--only`） | 拉起五个外部检索引擎后运行 `kxed-plugins` 全引擎读写、进程同步与容器停机暂停恢复测试 |
| `upload-s3` | rustfs | 拉起 `rustfs` 初始化桶后，依次运行 `kxed-plugins --features object-store-multipart --test object_store_s3` 与 `kxed-plugins --features livecell-object-store --test livecell_upload_s3` |

## 部署和性能验证

修改 Dockerfile 或 `deploy/` 清单后，须构建真实 `kxed-full-backend:local` 镜像并执行容器、EC2 代理与 Compose 冒烟：

```bash
docker build -f examples/full-backend/Dockerfile \
  --build-arg KXED_REVISION="$(git rev-parse HEAD)" \
  --build-arg KXED_VERSION="$(cargo metadata --locked --no-deps --format-version 1 | jq -r '.packages[] | select(.name == "kxed") | .version')" \
  -t kxed-full-backend:local .
tests/deploy/container-smoke.sh
tests/deploy/ec2-proxy-smoke.sh
deploy/compose/smoke.sh n1
```

修改热路径、Fabric 或 Resident 放置逻辑时，按 [性能与容量验收第 5 节](benchmark/docs/BENCH.md#5-可重复运行命令) 与 [benchmark README](benchmark/README.md#运行) 运行对应的 release 基准与多进程门禁。

## Pull request 证据

PR 描述严格按 `.github/pull_request_template.md` 填写三部分：

| 段落 | 必填内容 |
|---|---|
| Behavior | 用户可见行为变更、失败语义及对应的 `CHANGELOG.md` 条目 |
| 受影响合同 | 同步更新的合同、设计、教程、示例、部署清单及链接锚点 |
| Evidence | 最终提交上 `cargo xtask gate` 各步结果，以及按改动范围补跑的 `services rounds`、`release` 或基准门禁结果（缺失环境标 `UNKNOWN` 并注明原因） |
