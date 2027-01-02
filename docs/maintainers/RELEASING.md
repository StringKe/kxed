# 发布流程

先确认准备交付的是哪个包。根工作区、独立客户端和 npm 包使用各自的清单。把文档里的示例分别放在待发布工程和已发布版本下验证，避免读者按同一个版本号试用还在 `Unreleased` 的接口。

| 交付物 | 版本和发布依据 | 验证方式 |
| --- | --- | --- |
| Rust 框架与改名依赖 | [根清单](../../Cargo.toml)和 `cargo xtask publish-plan` | 检查下文的打包顺序与仓库外工程 |
| Fluent、Solid 与三个小游戏包 | 各自的 `package.json` | 按 [npm 手册](../how-to/NPM-PACKAGES.md)逐包检查产物与依赖 |
| 原生客户端 | [Rust 客户端](../../clients/Cargo.toml)中三个包均禁止发布，[Capacitor 桥](../../clients/capacitor/packages/capacitor/package.json)标为 `private` | 按[宿主说明](../../clients/README.md)检查依赖、平台资源和打包前置条件，另行管理应用签名 |

## 版本号规范与发布渠道门禁

Rust 框架当前只发布 `0.0.<N>-alpha`。Git 标签必须与工作区版本一致，前缀为 `v`。阶段限制由 `manifest-check`、`cargo xtask publish` 和 [Publish 工作流](../../.github/workflows/publish.yml) 共同检查。

## 上游副本与本地补丁说明

先核对[补丁清单](../../third_party/README.md)。改名的依赖随框架发布。根清单的 `[patch.crates-io]` 只在本仓库生效，外部项目直接声明 `kxed = "0.0.19-alpha"`。

## 确认用户能按新版本接入

1. 从 [Unreleased](../../CHANGELOG.md#unreleased) 提取会影响旧项目的改动。对照[能力索引](../reference/CAPABILITIES.md)核对特性名、配置迁移、废弃项和恢复方法。
2. 执行 `cargo xtask docs-check --strict-prose` 和 `cargo xtask guide-check`。后者在仓库源码上执行教程。手册的依赖示例用[git 写法](../guide/01-start.md#依赖怎么写)，页面里不逐条标注特性是否已发布。
3. 运行 [README 消费者检查](../../CONTRIBUTING.md#readme-consumer)。默认用本机打包结果，`--crates-io` 使用注册表。比较两次结果前先确认注册表里是否已有候选版本。

## 发布步骤

1. 运行 `cargo xtask bump-version --next-alpha --dry-run` 核对变更。确定版本后去掉 `--dry-run`，检查锁文件、示例和 [CHANGELOG](../../CHANGELOG.md)。
2. 执行 `cargo xtask publish-plan`，核对下表的依赖顺序。
3. 执行 `cargo xtask gate`。通过后在本地提交候选版本，用 `git status --porcelain` 确认工作区没有改动。
4. 对同一提交执行 `cargo xtask release`，并在 Linux 上执行 `cargo xtask reliability`。最后运行 `cargo xtask verify-all`，解决失败或环境缺失后重新验证。
5. 运行 `cargo xtask publish --alpha --dry-run` 和 `cargo xtask readme-consumer --out <空目录>`，检查打包和仓库外的安装结果。
6. 确认受影响的行为用例已通过。获准推送后，按[推送规则](../../AGENTS.md)将验证过的提交快进推送到 `main`。用 `gh run list --commit "$(git rev-parse HEAD)"` 确认该提交的 CI 全部通过。
7. 获准发布后，为同一提交创建签名标签并推送。确认 Publish 成功，所有包都已上架，GitHub Release 标为预发布。

发布中断时，先查失败包和已上架版本。工作流会跳过已上架的版本，手动重跑前核对标签与提交。

## 打包依赖顺序

发布计划包含 5 个改名的上游包，以及工作区中没有 `publish = false` 的 16 个 crate。先发布第 0 层，其余按层号递增。同层的 `kxed-sea-orm` 先于 `kxed-sea-orm-migration` 发布。

| 顺序 | crate |
|---|---|
| 0 | `kxed-chitchat`、`kxed-fred`、`kxed-llrt`、`kxed-sea-orm`、`kxed-sea-orm-migration` |
| 1 | `kxed-duration`、`kxed-i18n`、`kxed-view-core`、`kxed-view-macros` |
| 2 | `kxed-macros`、`kxed-utils`、`kxed-view` |
| 3 | `kxed-core` |
| 4 | `kxed-cli-ops`、`kxed-livecell`、`kxed-runtime`、`kxed-web-site` |
| 5 | `kxed-plugins` |
| 6 | `kxed-ledger`、`kxed-spreadsheet` |
| 7 | `kxed` |

## 发布后核对

- 运行 `cargo xtask readme-consumer --out <空目录> --crates-io`。示例应能编译，`GET /` 返回 200，进程正常停止。
- 检查 [docs.rs](https://docs.rs/kxed) 版本、镜像的版本标签和修订号，以及 `/metrics` 中的 `kxed_build_info`。
- 若 `HELLO_VERSION` 改变，在变更记录标明集群协议不兼容，按[整批替换](../../deploy/RECOVERY.md#不能滚动的升级)操作。
- 对照[首页](../../README.md)发起 REST 和 Procedure 两次请求。记录 HTTP 状态和正文，再验证不存在的路径返回 404。
