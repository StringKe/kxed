# 发布流程

本文写 kxed 的一次版本发布从准备到核对的全部步骤。门禁命令的含义见 [贡献指南](../CONTRIBUTING.md#本地门禁)，变更记录的写法见 [CHANGELOG](../CHANGELOG.md)。

workspace 里没有 `publish = false` 的 32 个 crate 一起发版，共用根 `Cargo.toml` 的 `[workspace.package] version`。

当前 kxed 不发布到 crates.io，也不打版本 tag：应用按 [README 快速开始](../README.md#快速开始) 从 git 仓库依赖，用 `Cargo.lock` 或 `rev` 固定 commit。一次推送前的发布检查只做下文第 1、4、5、6 步：第 2、3 步会把 `## [Unreleased]` 定成版本号并提升 workspace 版本，与「破坏性变化留在 Unreleased、不打版本」的约定冲突，它们与第 7 至 11 步、「发布后核对」只在决定发布到 crates.io 时才执行。

## 发布前提

`third_party/` 的三个补丁副本（清单见 [README 依赖补丁](../README.md#依赖补丁)）按两种方式接入，发布到 crates.io 时的处理不同：

| 副本 | 接入方式 | 发布到 crates.io 前 |
|---|---|---|
| `kxed-chitchat`、`kxed-fred` | 根 `Cargo.toml` `[workspace.dependencies]` 里改名的 path 依赖（`package = "kxed-chitchat"`、`package = "kxed-fred"`），不在 workspace members 里，不随 `cargo publish --workspace` 上传 | crates.io 上没有这两个包，`kxed-fabric`、`kxed-task`、`kxed-plugin-redis` 等依赖它们的 crate 上传会失败。二选一：先单独发布这两个副本（下表第 0 行），或按 [`third_party/README.md`](../third_party/README.md) 的删除条件改回上游版本 |
| `sqlx-core` | 根 `Cargo.toml` 的 `[patch.crates-io]` | 照常发布；下游应用要自己写 `[patch.crates-io]` 才能拿到修复，漏写时编译期标记让编译失败，见 [README 依赖补丁](../README.md#依赖补丁) |

每次发布先按 `third_party/README.md` 的删除条件核对上游：上游已发布包含同一修复的版本时，按该条件删除副本并升级依赖，再发布。

## 步骤

1. 核对 `third_party/` 的删除条件，确认 README「快速开始」与「依赖补丁」里的写法与本次发布一致：`cargo xtask docs-check` 核对「快速开始」不带补丁表、「依赖补丁」覆盖根 `Cargo.toml` 的全部补丁；`cargo xtask readme-consumer --rev <已推送的 commit> --out <dir>` 从「快速开始」生成仓库外工程，构建、启动并请求 `GET /`，验证默认组合的 git 依赖用户路径；再加 `--patch-guard` 验证开网络 SQL feature 时补丁表必需且足够。
2. 把 `CHANGELOG.md` 的 `## [Unreleased]` 改为 `## [x.y.z] - YYYY-MM-DD`，在它上方新建空的 `## [Unreleased]`。「破坏性变化」的每一条都链接到 [升级指南](UPGRADING.md) 的对应小节，那里写改前改后与定位旧写法的搜索式；`cargo xtask docs-check` 拒绝没有链接的条目。
3. 改根 `Cargo.toml` 的 `[workspace.package] version`，以及 workspace 内部依赖写的 `version`，运行 `cargo update --workspace` 让 `Cargo.lock` 跟上。
4. 运行 `cargo xtask gate`，全部 PASS。
5. 运行 `KXED_DEPLOY_DOCKER=1 cargo xtask release`，[本地门禁](../CONTRIBUTING.md#本地门禁)列出的 release 步骤全部 PASS，deploy-static 不得有 SKIP。
6. 在 Linux root 环境运行 `cargo xtask reliability`，结果没有 FAIL；UNKNOWN 的步骤在发布说明里列出原因与解除条件，并同步 [已知问题](KNOWN-ISSUES.md)。第 4 至 6 步可以用一次 `cargo xtask verify-all` 完成，它把结果按 revision 写进 `docs/verification/`。
7. 运行发布前 fuzz：本机 `cargo xtask fuzz run --seconds 1200`，在 Linux 上（macOS 用 OrbStack 容器）运行 `cargo xtask fuzz run --seconds 60`，后者以 ASan 构建；两份结果按 revision 写进 `docs/verification/`，见 [贡献指南](../CONTRIBUTING.md#fuzz)。verify-all 的 fuzz 阶段不能代替这一步。
8. 提交版本改动，打签名 tag：`git tag -s vX.Y.Z -m 'kxed vX.Y.Z'`。
9. 按「发布前提」处理 `kxed-chitchat`、`kxed-fred`，确认它们已在 index 里可见或已改回上游版本，再运行 `cargo publish --locked --workspace`。Cargo 按依赖顺序逐个上传，每上传一个都等它在 index 里可见，再上传依赖它的下一个。
10. 推送提交与 tag：`git push origin main` 与 `git push origin vX.Y.Z`。
11. 按下一节核对发布结果。

`cargo publish --workspace` 中途失败时，已上传的 crate 不能撤回。修正后用 `cargo publish --locked -p <crate>` 按下表顺序补传剩余的 crate：

| 顺序 | crate |
|---|---|
| 0 | `kxed-chitchat`、`kxed-fred`（在 `third_party/chitchat`、`third_party/fred` 目录运行 `cargo publish`：副本不属于根 workspace，没有根锁可以 `--locked`；已改回上游版本时跳过） |
| 1 | `kxed-macros`、`kxed-plugin-seaorm-macros`、`kxed-plugin-settings-macros`、`kxed-i18n` |
| 2 | `kxed-core` |
| 3 | `kxed-fabric`、`kxed-task`、`kxed-plugin-redis`、`kxed-plugin-object-store`、`kxed-plugin-http-client`、`kxed-plugin-openapi`、`kxed-plugin-inspect`、`kxed-plugin-i18n`、`kxed-livecell` |
| 4 | `kxed-plugin-seaorm`、`kxed-event`、`kxed-presence`、`kxed-resident`、`kxed-plugin-cache`、`kxed-plugin-security`、`kxed-livecell-sdui` |
| 5 | `kxed-plugin-session`、`kxed-plugin-search`、`kxed-plugin-notify`、`kxed-plugin-features`、`kxed-plugin-templates`、`kxed-livecell-fly` |
| 6 | `kxed-plugin-auth`、`kxed-plugin-settings` |
| 7 | `kxed-plugin-authz` |
| 8 | `kxed-plugin-livecell` |
| 9 | `kxed` |

每个 crate 排在它全部 workspace 依赖（normal、optional、dev 与 build，含 `[target.<cfg>]` 下的同名段）所在行的下一行，同一行的 crate 互不依赖，顺序任意；每一行都要等上一行全部在 index 里可见。`kxed-core` 依赖 `kxed-macros` 以再导出 derive，因此单独成行。`kxed-plugin-cache`、`kxed-plugin-security` 与 `kxed-plugin-session` 可选依赖 `kxed-plugin-redis`，`kxed-livecell` 的测试依赖 `kxed-core`，`kxed-plugin-seaorm` 可选依赖 `kxed-plugin-object-store`，`kxed-plugin-templates` 的测试依赖 `kxed-plugin-security`，因此都不与被依赖方同行。

## 发布后核对

| 核对项 | 方法 | 预期 |
|---|---|---|
| 文档入口 | 打开 crates.io 上 `kxed` 与各 capability crate 页面的 Documentation 链接 | 指向仓库的 `docs/README.md`；第 5 步 `package` 步已核对每个 crate 的 `documentation` 字段，API 文档的正确性由 `rustdoc` 步以 `-D warnings` 检查，不依赖 docs.rs |
| crate 可解析 | 在仓库外新建工程依赖 `kxed = "X.Y.Z"` 并写上 README 的 `[patch.crates-io]`，运行 `cargo generate-lockfile` 与 `cargo check` | 成功；`cargo tree -i <crate>` 对补丁表每一项都显示补丁来源 |
| 镜像版本 | 用 `--build-arg KXED_VERSION=X.Y.Z --build-arg KXED_REVISION=<tag 对应的 commit>` 构建 `examples/full-backend/Dockerfile`，读镜像 LABEL | `org.opencontainers.image.version` 为 `X.Y.Z`，`org.opencontainers.image.revision` 为该 commit |
| 运行版本 | 启动镜像，读 `/metrics` 的 `kxed_build_info` | `kxed_version="X.Y.Z"`，`revision` 为该 commit，`hello_version` 与 `kxed_fabric::HELLO_VERSION` 一致 |

`hello_version` 变化表示 Fabric wire 不兼容，新旧版本的进程建不成 session，滚动升级要整批替换，发布说明里必须写明。
