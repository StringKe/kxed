# 发布流程

## 版本号规范与发布渠道门禁

当前只发布 `0.0.<N>-alpha`。Git 标签必须与工作区版本一致，前缀为 `v`。阶段限制由 `manifest-check`、`cargo xtask publish` 和 [Publish 工作流](../../.github/workflows/publish.yml) 共同检查。

## 上游副本与本地补丁说明

先核对[补丁清单](../../third_party/README.md)。改名的依赖随框架发布。根清单的 `[patch.crates-io]` 只在本仓库生效，外部项目直接声明 `kxed = "0.0.19-alpha"`。

## 发布步骤

1. 运行 `cargo xtask bump-version --next-alpha --dry-run` 核对变更。确定版本后去掉 `--dry-run`，检查锁文件、示例和 [CHANGELOG](../../CHANGELOG.md)。
2. 执行 `cargo xtask publish-plan`，核对下表的依赖顺序。
3. 执行 `cargo xtask gate`。通过后在本地提交候选版本，用 `git status --porcelain` 确认工作区没有改动。
4. 对同一提交执行 `KXED_DEPLOY_DOCKER=1 cargo xtask release`，并在 Linux 上执行 `cargo xtask reliability`。最后运行 `cargo xtask verify-all`，解决失败或环境缺失后重新验证。
5. 运行 `cargo xtask publish --alpha --dry-run` 和 `cargo xtask readme-consumer --out <空目录>`，检查打包和仓库外的安装结果。
6. 获准发布后，将验证过的提交快进推送到 `main`。用 `gh run list --commit "$(git rev-parse HEAD)"` 确认该提交的 CI 全部通过。
7. 为同一提交创建签名标签并推送。确认 Publish 成功，所有包都已上架，GitHub Release 标为预发布。

发布中断时，先查失败包和已上架版本。工作流会跳过已上架的版本，手动重跑前核对标签与提交。

## 打包依赖顺序

发布计划包含 4 个改名的上游包，以及工作区中没有 `publish = false` 的 16 个 crate。先发布第 0 层，其余按层号递增。同层的 `kxed-sea-orm` 先于 `kxed-sea-orm-migration` 发布。

| 顺序 | crate |
|---|---|
| 0 | `kxed-chitchat`、`kxed-fred`、`kxed-sea-orm`、`kxed-sea-orm-migration` |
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
- 前端与小游戏 npm 包（`@kxed/solid`、`@kxed/game-core`、`@kxed/game-pixi`、`@kxed/game-web`）的打包检查与发布流程见[前端 npm 包接入与发布](../how-to/NPM-PACKAGES.md)。
