# kxed 代理协作与验证约定

先看[仓库约束](CLAUDE.md)和[贡献指南](CONTRIBUTING.md)。按任务可直接查以下入口。

| 需要确认的内容 | 入口 |
| --- | --- |
| 哪个包负责实现，用户从哪里启用 | [仓库布局](docs/maintainers/LAYOUT.md)与[主包能力索引](docs/reference/CAPABILITIES.md) |
| 功能新增或修复后哪些页面要同步 | [文档联动表](docs/maintainers/WRITING.md#哪些改动要一起写)、[教程目录](docs/guide/README.md)和[变更记录](CHANGELOG.md) |
| 怎样验证改动和处理缺失的环境 | [测试目录](tests/README.md)、[工具说明](tools/xtask/README.md)和[验证规则](.claude/rules/verification-gates.md) |

## 推送 `main` 的两层验证规则

### 本地按本次推送的内容检查

从待推提交所在的检出目录推送，确保 `HEAD` 与推往 `main` 的提交一致。[推送钩子](.githooks/pre-push)按远端旧提交到本次新提交的范围逐个检查，钩子已运行的检查无需预先再跑一遍。

- **纯文档**只需通过 `cargo xtask docs-check --strict-prose`。所有更新都必须从已知基线快进到当前 `HEAD`，每次文件变更都仅涉及普通、不可执行的 `*.md` 或 `docs/design/` 下的 `*.pen`。教程和可执行示例按[写作手册](docs/maintainers/WRITING.md#验证)另验。
- **其他推送**涉及 `main` 时必须通过 `cargo xtask ci-fast`，另跑受影响模块的定向行为测试。代码与文档混推、先改代码再撤销、首次推送或无法确认范围都走这条规则。九项快检与 [CI Fast](.github/workflows/ci-fast.yml) 共用[检查定义](tools/xtask/src/ci_fast/mod.rs)。

快检的 `gates` 组包含 `fmt`、`xtask-test`、`code-shape`、`manifest-check`、`docs-check`、`procedure-integration`。`lint` 组包含 `clippy`（全特性）、`clippy-default`（默认特性）和 `clippy-backends`（四包 30 项单后端组合）。失败后按提示用 `cargo xtask ci-fast --from <step>` 续跑。局部检查见[推送前快检](tools/xtask/README.md#推送前快检)。

### 远端 CI 后台执行全量测试

推送 `main` 后，GitHub Actions 继续运行 `CI` 与 `CI Fast (Shadow)`。全量测试包括核心包、运行时、Livecell、插件、主包冒烟、示例和打包演练。提交方无需阻塞等待全量结束。若远端报红，提交方须在当轮拉取日志、定位并修复，直到检查通过。

## 本地 Git 钩子

新检出仓库后执行一条命令启用受控钩子：

```bash
cargo xtask hooks install
```

（等效于 `git config core.hooksPath .githooks`，多 worktree 仓库写入主配置后对全部 worktree 生效。）

- `.githooks/pre-commit`：仅对暂存区内的 `.rs` 文件执行秒级 `rustfmt --check`（自动按最近 `Cargo.toml` 识别 edition），在提交前拦截格式问题。
- `.githooks/pre-push` 对纯文档执行严格文档检查。其余更新只要包含 `refs/heads/main` 就执行完整快检，仅推其他分支执行 `cargo fmt --all -- --check`。只删除引用时无待检内容。
