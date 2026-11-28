# 发布流程

kxed 所有公开 crate 同步发布至 crates.io，并通过 GitHub Actions 统一执行持续集成与版本发布流程。业务项目按 [README 快速开始](../README.md#快速开始) 直接从 crates.io 引入依赖（`cargo add kxed@0.0.1-alpha` 或在 `Cargo.toml` 声明 `kxed = "0.0.1-alpha"`），无需配置任何本地路径或依赖补丁。

## 版本号规范与发布渠道门禁

全仓严格执行三段版本号规则，并在发布工具链中原生支持 `0.0.x-alpha` -> `0.0.x-beta` -> `0.0.x` 正式版三档渠道演进：

| 版本段位或渠道 | 职责与格式定义 | 当前状态与门禁规则 |
|---|---|---|
| 第 1 位（Major） / 第 2 位（Minor） | 大版本架构迭代 / 小版本特性集迭代 | 当前固定为 `0.0`（日常发版不跳升主次版本号） |
| Alpha 渠道（`0.0.<N>-alpha`） | 快速迭代预发布版，Git 标签 `v0.0.<N>-alpha`（GitHub Release 标 `prerelease: true`） | **当前唯一激活渠道**：首发 `0.0.1-alpha`，日常迭代递增为 `0.0.2-alpha`、`0.0.3-alpha` |
| Beta 渠道（`0.0.<N>-beta`） | 特性收敛预发布版，Git 标签 `v0.0.<N>-beta`（GitHub Release 标 `prerelease: true`） | 架构已支持，当前被阶段门禁拦截 |
| Stable 正式版渠道（`0.0.<N>`） | 无后缀正式稳定版，Git 标签 `v0.0.<N>`（GitHub Release 标 `prerelease: false`） | 架构已支持，当前被阶段门禁拦截（不发任何正式版） |

当前阶段只发布 `0.0.x-alpha` 预发布版。`manifest-check`、`cargo xtask publish`（默认锁定 `ACTIVE_RELEASE_STAGE = Alpha`，受 `KXED_RELEASE_STAGE_GATE` 控制）与 `.github/workflows/publish.yml`（顶层锁定 `RELEASE_STAGE_GATE: alpha`）共同执行硬门禁拦截：未显式切换阶段开关前，任何 `0.0.x-beta` 或无后缀 `0.0.x` 正式版版本号与 Git 标签一律直接报错拒绝，杜绝误发正式版。

当前工作区里没有 `publish = false` 的 46 个 crate 共用根 `Cargo.toml` 的 `[workspace.package] version`，连同 `third_party/` 下的 4 个第 0 层改名直接依赖包，每次发版共向 crates.io 按拓扑顺序发布 50 个 crate。

## 上游副本与本地补丁说明

仓库 `third_party/` 目录维护的上游补丁副本按分发方式分为两类（逐项改动背景与退役条件见 [`third_party/README.md`](../third_party/README.md)）：

| 类别与包名 | 分发与接入方式 | 外部消费者影响 |
|---|---|---|
| `kxed-chitchat`、`kxed-fred`、`kxed-sea-orm`、`kxed-sea-orm-migration` | 赋予统一版本 `0.0.x-alpha` 作为第 0 层直接依赖发布至 crates.io | 随 `kxed` 自动从 crates.io 解析下载，业务工程零配置 |
| `sqlx-core`、`sqlx-sqlite`、`object_store` | 声明在仓库根 `Cargo.toml` 的 `[patch.crates-io]` 中 | 仅作用于本仓库门禁测试与官方容器镜像构建；外部消费者从 crates.io 安装 `kxed` 无需配置任何补丁 |

每次准备新版本前，按 [`third_party/README.md`](../third_party/README.md) 核查上游是否已发布包含等价修复的新版本；一旦上游修复到位，立即升级上游依赖并按退场步骤移除本地副本。

## 发布步骤

按顺序执行以下 6 步完成本地门禁验收与自动化发版：

1. **一键更新版本号与变更日志**：运行 `cargo xtask bump-version --next-alpha`（支持 `--dry-run` 预演或传入显式目标版本 `0.0.<N>-alpha`，受阶段门禁保护），自动同步根 `Cargo.toml`、第 0 层 4 个副本、外部消费者测试 fixture、前端配套包、教程文档、`CHANGELOG.md` 归档节以及 `Cargo.lock` / `desktop/Cargo.lock`，并自动执行 `manifest-check`；随后运行 `cargo xtask publish-plan` 核对 50 个可发布包的拓扑层级。
2. **执行本地静态与全栈门禁**：运行 `cargo xtask gate` 确保全步骤 `PASS`；运行 `KXED_DEPLOY_DOCKER=1 cargo xtask release` 确保打包、许可证、rustdoc 与部署静态校验全部 `PASS` 且无 `SKIP`（前置工具见 [贡献指南](../CONTRIBUTING.md#本地门禁)）。
3. **执行可靠性与全量聚合验证**：在具备 root 权限的 Linux 环境运行 `cargo xtask reliability`；收尾阶段执行统一入口 `cargo xtask verify-all`（覆盖 gate、release、基准、部署冒烟、真实数据库/KV 轮次、fuzz、reliability 与 `readme-consumer`），确保报告零 `FAIL`、零 `UNKNOWN`。
4. **本地干跑打包与独立消费者验证**：运行 `cargo xtask publish --alpha --dry-run`（命令同时支持 `--beta`、`--stable` 或 `--stage <alpha|beta|stable>`，当前门禁仅放行 `alpha`）预检全部 50 个 crate 的可打包性，并执行 `cargo xtask readme-consumer --out <dir>` 确认根 README「快速开始」工程在零补丁下编译启动并响应 `GET / -> 200`。
5. **单线快进推送主干**：提交版本变更并以单线历史快进（fast-forward）推送到 `main` 分支，等待 GitHub Actions 工作流 `CI`（`.github/workflows/ci.yml`）全部通过。
6. **推送版本标签触发全自动发版**：创建并推送签名标签 `git tag -s v0.0.<N>-alpha -m "kxed v0.0.<N>-alpha" && git push origin v0.0.<N>-alpha`，触发 GitHub Actions 工作流 `Publish`（`.github/workflows/publish.yml`，监听 `v0.0.*` 标签与 `workflow_dispatch` 手动触发）。工作流核验 `RELEASE_STAGE_GATE: alpha` 与 `tag == v<version>` 通过后，通过 4 棒串行自动接力与 crates.io 漏桶感知节拍器（新 crate 5 个 burst 后每 10 分钟 1 个，已有 crate 30 个 burst 后每分钟 1 个，已上架版本自动 `SKIP`）无人值守发布全部 50 个包，并在 50/50 全部上架后自动创建 GitHub Release（`alpha` / `beta` 标记 `prerelease: true`）。

## 打包依赖顺序

下表列出第 `0 -> 10` 层共 50 个可发布 crate 的拓扑发布顺序。`cargo xtask docs-check` 会自动比对各 `Cargo.toml`（含 normal、optional、dev、build 及平台专属依赖）：每一层只依赖更小层号的包，同层之间互不依赖，第 0 层按内部依赖顺序依次发布。

| 顺序 | crate |
|---|---|
| 0 | `kxed-chitchat`、`kxed-fred`、`kxed-sea-orm`、`kxed-sea-orm-migration` |
| 1 | `kxed-duration`、`kxed-i18n`、`kxed-plugin-draw`、`kxed-plugin-seaorm-macros`、`kxed-plugin-settings-macros` |
| 2 | `kxed-macros` |
| 3 | `kxed-core` |
| 4 | `kxed-fabric`、`kxed-procedure`、`kxed-task`、`kxed-plugin-consensus`、`kxed-plugin-redis`、`kxed-plugin-object-store`、`kxed-plugin-http-client`、`kxed-plugin-inspect`、`kxed-plugin-i18n`、`kxed-livecell` |
| 5 | `kxed-plugin-seaorm`、`kxed-event`、`kxed-presence`、`kxed-resident`、`kxed-plugin-cache`、`kxed-plugin-ip`、`kxed-plugin-openapi`、`kxed-plugin-reliable-push`、`kxed-plugin-security`、`kxed-plugin-rpc-grpc`、`kxed-plugin-rpc-mcp`、`kxed-plugin-rpc-ts`、`kxed-plugin-rpc-java`、`kxed-plugin-rpc-php`、`kxed-livecell-sdui` |
| 6 | `kxed-plugin-session`、`kxed-plugin-search`、`kxed-plugin-notify`、`kxed-plugin-features`、`kxed-plugin-state-machine`、`kxed-plugin-templates`、`kxed-plugin-device-lease`、`kxed-plugin-ledger`、`kxed-livecell-fly` |
| 7 | `kxed-plugin-auth`、`kxed-plugin-settings` |
| 8 | `kxed-plugin-authz` |
| 9 | `kxed-plugin-livecell` |
| 10 | `kxed` |

## 发布后核对

工作流执行完毕及构建生产容器镜像后，按以下四项做最终核对：

| 核对项 | 检查方法 | 预期结果 |
|---|---|---|
| crates.io 真实安装验证 | 运行 `cargo xtask readme-consumer --out <dir> --crates-io` | 仓库外独立工程直接从 crates.io 拉取 `0.0.<N>-alpha` 编译启动、`GET /` 返回 HTTP 200 并干净停机 |
| GitHub Release 与文档元数据 | 检查 GitHub Releases 页面及 `https://docs.rs/kxed` | 对应 `v0.0.<N>-alpha` 带有 `Pre-release` 标记；`Cargo.toml` 的 `documentation` 指向 `docs.rs` 且本地 `rustdoc -D warnings` 零警告 |
| 容器镜像版本标签 | 构建 `examples/full-backend/Dockerfile` 时传入 `--build-arg KXED_VERSION=<version> --build-arg KXED_REVISION=<commit>` 并检查镜像 `LABEL` | `org.opencontainers.image.version` 等于工作区 `0.0.<N>-alpha` 版本，`org.opencontainers.image.revision` 等于对应提交号 |
| 线上运行指标身份 | 启动容器并抓取运维端口 `/metrics` 中的 `kxed_build_info` 指标 | `kxed_version`、`revision` 与构建参数一致，`hello_version` 与代码常量 `kxed_fabric::HELLO_VERSION` 一致 |

注意：若新版本修改了 `kxed_fabric::HELLO_VERSION`，代表节点间内部网格通信协议发生不兼容调整，不同协议版本的进程无法建立集群会话，线上集群升级必须执行整批停机替换，并在 [CHANGELOG](../CHANGELOG.md) 中醒目注明。
