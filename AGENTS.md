# kxed 代理协作与验证约定

先看[仓库约束](CLAUDE.md)和[贡献指南](CONTRIBUTING.md)。按任务可直接查以下入口。

| 需要确认的内容 | 入口 |
| --- | --- |
| 哪个包负责实现，用户从哪里启用 | [仓库布局](docs/maintainers/LAYOUT.md)与[主包能力索引](docs/reference/CAPABILITIES.md) |
| 功能新增或修复后哪些页面要同步 | [文档联动表](docs/maintainers/WRITING.md#哪些改动要一起写)、[教程目录](docs/guide/README.md)和[变更记录](CHANGELOG.md) |
| 怎样验证改动和处理缺失的环境 | [测试目录](tests/README.md)、[工具说明](tools/xtask/README.md)和[验证规则](.claude/rules/verification-gates.md) |

## 提交和推送检查

- [提交钩子](.githooks/pre-commit)只用 `rustfmt` 分批检查本次暂存的 Rust 源文件。没有待查文件时直接返回。
- [推送钩子](.githooks/pre-push)对 `main` 和其他分支按改动范围检查。推往 `main` 的提交须与当前 `HEAD` 一致。只删除引用时不运行检查。
- 纯文档推送只运行 `cargo xtask docs-check --strict-prose`。教程和可执行示例按[写作手册](docs/maintainers/WRITING.md#验证)另验。
- 其他推送检查待推版本中改动的 Rust 文件格式，并对直接改动的包运行 `cargo check --locked --all-features --manifest-path <包的 Cargo.toml>`。改到测试、示例、基准或包清单时，给该包加上 `--all-targets`。
- 改动包含 `crates/livecell/web/` 时，钩子先在该目录运行 `vp check`。缺少 `node_modules` 会中止推送，先在该目录运行 `npm ci`。前端测试和产物比对由远端 CI 执行。
- 只改 A 包时，Cargo 按需编译 A 的依赖，不额外选择使用 A 的包和无关包。跨包移动文件时检查两端仍存在的包。共享清单、锁文件、客户端和 fuzz 的处理见[推送前快检](tools/xtask/README.md#推送前快检)。

改动人按[贡献指南](CONTRIBUTING.md#先选检查范围)完成开发验证，另跑受影响用例。钩子已运行的检查无需重复执行。提交和推送都不要求在本地运行整套 `cargo xtask ci-fast`。

## 远端 CI

推送 `main` 后，GitHub Actions 运行 `CI` 与 `CI Fast (Shadow)`，覆盖全仓格式、Clippy、后端组合、跨包测试、示例、Livecell 前端、客户端 npm 包、Vite 插件产物和打包演练。需要在本地复现时，按[检查定义](tools/xtask/src/ci_fast/mod.rs)选择对应的 `cargo xtask ci-fast` 步骤。提交方无需阻塞等待全量结束。若远端报红，提交方须在当轮拉取日志、定位并修复，直到检查通过。

## 启用本地 Git 钩子

首次检出运行 `cargo xtask hooks install`，用 `cargo xtask hooks status` 确认配置。多个 worktree 共用 `core.hooksPath = .githooks`，各自运行当前检出的脚本。
