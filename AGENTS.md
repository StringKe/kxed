# kxed 代理协作与验证约定

先看[仓库约束](CLAUDE.md)和[贡献指南](CONTRIBUTING.md)。按任务可直接查以下入口。

| 需要确认的内容 | 入口 |
| --- | --- |
| 哪个包负责实现，用户从哪里启用 | [仓库布局](docs/maintainers/LAYOUT.md)与[主包能力索引](docs/reference/CAPABILITIES.md) |
| 功能新增或修复后哪些页面要同步 | [文档联动表](docs/maintainers/WRITING.md#哪些改动要一起写)、[教程目录](docs/guide/README.md)和[变更记录](CHANGELOG.md) |
| 怎样验证改动和处理缺失的环境 | [测试目录](tests/README.md)、[工具说明](tools/xtask/README.md)和[验证规则](.claude/rules/verification-gates.md) |

## 推送 `main` 的两层验证规则

框架规模较大，推 `main` 时本地只跑快检与受影响用例，全量测试交给远端 CI 后台执行：

1. **推送前本地必过（Fast 层 + 定向测试）**
   - 推送 `main` 之前必须运行并通过 `cargo xtask ci-fast`（与 `.github/workflows/ci-fast.yml` 共用 `tools/xtask/src/ci_fast/mod.rs` 同一份定义）：
     - `gates` 组：`fmt`、`xtask-test`、`code-shape`、`manifest-check`、`docs-check`、`procedure-integration`
     - `lint` 组：`clippy`（全特性）、`clippy-default`（默认特性）、`clippy-backends`（四包 30 项单后端特性组合）
   - 失败后按提示用 `cargo xtask ci-fast --from <step>` 续跑，局部检查可用 `--group gates|lint` 或 `--only <step>`。
   - 同时运行本次改动直接涉及模块的定向行为测试。
2. **远端 CI 后台兜底（全量测试层）**
   - 全量测试（`core/runtime/livecell`、`plugins`、`facade/smoke`、`examples` 与打包演练）仅在远端 GitHub Actions（`CI` 与 `CI Fast (Shadow)`）后台运行，推 `main` 后不阻塞等待全量跑完。
   - 若远端 CI 报红，由对应提交方在当轮拉日志定位并修回绿，禁止把红态留给后续提交。

## 本地 Git 钩子

新检出仓库后执行一条命令启用受控钩子：

```bash
cargo xtask hooks install
```

（等效于 `git config core.hooksPath .githooks`，多 worktree 仓库写入主配置后对全部 worktree 生效。）

- `.githooks/pre-commit`：仅对暂存区内的 `.rs` 文件执行秒级 `rustfmt --check`（自动按最近 `Cargo.toml` 识别 edition），在提交前拦截格式问题。
- `.githooks/pre-push`：推送 `refs/heads/main` 时自动执行 `cargo xtask ci-fast`；推送其他分支执行 `cargo fmt --all -- --check`。
