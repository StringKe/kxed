# 发布流程

本文写 kxed 的一次版本发布从准备到核对的全部步骤。门禁命令的含义见 [贡献指南](../CONTRIBUTING.md#本地门禁)，变更记录的写法见 [CHANGELOG](../CHANGELOG.md)。

workspace 里没有 `publish = false` 的 23 个 crate 一起发版，共用根 `Cargo.toml` 的 `[workspace.package] version`。

当前 kxed 不发布到 crates.io，也不打版本 tag：应用按 [README 快速开始](../README.md#快速开始) 从 git 仓库依赖，用 `Cargo.lock` 或 `rev` 固定 commit。一次推送前的发布检查只做下文第 1 至 6 步；第 7 至 10 步与「发布后核对」在决定发布到 crates.io 时才执行。

## 发布前提

`third_party/` 的全部补丁（清单见 [README 依赖补丁](../README.md#依赖补丁)）只对本 workspace 构建的二进制生效。crates.io 上的 kxed 依赖的是上游原版，下游应用要自己写 `[patch.crates-io]` 才能拿到补丁里的修复，见 [README 依赖补丁](../README.md#依赖补丁)。每次发布先按 [`third_party/README.md`](../third_party/README.md) 的删除条件核对上游：上游已发布包含同一修复的版本时，先删除对应副本、`[patch.crates-io]` 条目与 `exclude` 并升级依赖，再发布。

## 步骤

1. 核对 `third_party/` 的删除条件，确认 README「快速开始」与「依赖补丁」里的写法与本次发布一致：`cargo xtask docs-check` 核对「快速开始」不带补丁表、「依赖补丁」覆盖根 `Cargo.toml` 的全部补丁；`cargo xtask readme-consumer --rev <已推送的 commit> --out <dir>` 从「快速开始」生成仓库外工程，在 `<dir>` 里 `cargo run` 验证默认组合的 git 依赖用户路径；再加 `--patch-guard` 验证开网络 SQL feature 时补丁表必需且足够。
2. 把 `CHANGELOG.md` 的 `## [Unreleased]` 改为 `## [x.y.z] - YYYY-MM-DD`，在它上方新建空的 `## [Unreleased]`。「破坏性变化」的每一条都链接到 [升级指南](UPGRADING.md) 的对应小节，那里写改前改后与定位旧写法的搜索式；`cargo xtask docs-check` 拒绝没有链接的条目。
3. 改根 `Cargo.toml` 的 `[workspace.package] version`，以及 workspace 内部依赖写的 `version`，运行 `cargo update --workspace` 让 `Cargo.lock` 跟上。
4. 运行 `cargo xtask gate`，全部 PASS。
5. 运行 `KXED_DEPLOY_DOCKER=1 cargo xtask release`：package、license、rustdoc、compose、deploy-static 与 perf-smoke 全部 PASS，deploy-static 不得有 SKIP。
6. 在 Linux root 环境运行 `cargo xtask reliability`，结果没有 FAIL；UNKNOWN 的步骤在发布说明里列出原因与解除条件，并同步 [已知问题](KNOWN-ISSUES.md)。第 4 至 6 步可以用一次 `cargo xtask verify-all` 完成，它把结果按 revision 写进 `docs/verification/`。
7. 提交版本改动，打签名 tag：`git tag -s vX.Y.Z -m 'kxed vX.Y.Z'`。
8. 运行 `cargo publish --locked --workspace`。Cargo 按依赖顺序逐个上传，每上传一个都等它在 index 里可见，再上传依赖它的下一个。
9. 推送提交与 tag：`git push origin main` 与 `git push origin vX.Y.Z`。
10. 按下一节核对发布结果。

`cargo publish --workspace` 中途失败时，已上传的 crate 不能撤回。修正后用 `cargo publish --locked -p <crate>` 按下表顺序补传剩余的 crate：

| 顺序 | crate |
|---|---|
| 1 | `kxed-core`、`kxed-macros`、`kxed-plugin-seaorm-macros`、`kxed-livecell` |
| 2 | `kxed-fabric`、`kxed-task`、`kxed-plugin-redis`、`kxed-plugin-cache`、`kxed-plugin-security`、`kxed-plugin-seaorm`、`kxed-plugin-object-store`、`kxed-plugin-templates`、`kxed-livecell-sdui` |
| 3 | `kxed-event`、`kxed-presence`、`kxed-resident`、`kxed-plugin-session`、`kxed-plugin-search`、`kxed-livecell-fly` |
| 4 | `kxed-plugin-auth` |
| 5 | `kxed-plugin-authz` |
| 6 | `kxed-plugin-livecell` |
| 7 | `kxed` |

同一行的 crate 互不依赖，顺序任意；每一行都要等上一行全部在 index 里可见。

## 发布后核对

| 核对项 | 方法 | 预期 |
|---|---|---|
| docs.rs 构建 | 打开 `https://docs.rs/crate/kxed/X.Y.Z/builds` 与各 capability crate 的同一页面 | 构建成功；`kxed` 按 `[package.metadata.docs.rs]` 以 all-features 与 `--cfg docsrs` 构建 |
| crate 可解析 | 在仓库外新建工程依赖 `kxed = "X.Y.Z"` 并写上 README 的 `[patch.crates-io]`，运行 `cargo generate-lockfile` 与 `cargo check` | 成功；`cargo tree -i <crate>` 对补丁表每一项都显示补丁来源 |
| 镜像版本 | 用 `--build-arg KXED_VERSION=X.Y.Z --build-arg KXED_REVISION=<tag 对应的 commit>` 构建 `examples/full-backend/Dockerfile`，读镜像 LABEL | `org.opencontainers.image.version` 为 `X.Y.Z`，`org.opencontainers.image.revision` 为该 commit |
| 运行版本 | 启动镜像，读 `/metrics` 的 `kxed_build_info` | `kxed_version="X.Y.Z"`，`revision` 为该 commit，`hello_version` 与 `kxed_fabric::HELLO_VERSION` 一致 |

`hello_version` 变化表示 Fabric wire 不兼容，新旧版本的进程建不成 session，滚动升级要整批替换，发布说明里必须写明。
