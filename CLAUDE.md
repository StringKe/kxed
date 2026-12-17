# kxed

kxed 是 Rust backend framework：单二进制覆盖 HTTP、WebSocket、TCP、UDP、Task、Cron、Event、Resident，`N=1` 与 `N>1` 共享同一套 API；`NodeId`、membership、mesh、`tell`、`ask` 与 HRW 放置留在内部 Fabric，不进入 `kxed::prelude`。

仓库结构、文档职责与发版流程分别见 `docs/maintainers/LAYOUT.md`、`docs/maintainers/WRITING.md`、`docs/maintainers/RELEASING.md`。

## 关键约束

- 所有 `cargo` 命令带 `--locked`；改动根 `Cargo.lock` 后同步执行 `cargo xtask fuzz lock` 并提交 `fuzz/Cargo.lock`。
- 完成声明须附当前运行证据；无法执行的检查标 `UNKNOWN`，静态阅读不能写 `PASS`。
- 推送 `origin/main` 遵循 [AGENTS.md](AGENTS.md) 的两层验证约定：推前本地必须通过 `cargo xtask ci-fast` 与受影响模块定向测试；全量测试留给远端 CI 后台运行，不阻塞等待，报红由提交方当轮修绿。新检出仓库先跑 `cargo xtask hooks install` 启用提交前格式检查与推前快检钩子。
- 行为变化同步更新合同、教程、示例与 `CHANGELOG.md`；文档仅维护简体中文版，不跨文档复制细节。
- 预发布阶段禁止堆积向后兼容包袱：升级 API、配置或协议时直接替换并删除旧路径，不保留 `#[deprecated]` 别名、双轨字段或兼容垫片（除非明确经用户批准用于跨发版平滑切换）。
- 依赖优先成熟通用库，按维护状态、传递依赖规模与锁文件复用度取舍。

## Done means

```bash
cargo test --locked -p xtask
cargo xtask code-shape
```

完整门禁见 `.claude/rules/verification-gates.md`；规则入口（按 `paths:` 自动按需加载）：

- `.claude/rules/code-shape.md` -- 代码形状
- `.claude/rules/dependency-direction.md` -- 依赖方向
- `.claude/rules/livecell-boundary.md` -- Livecell 应用边界
- `.claude/rules/plugin-storage.md` -- 插件存储后端标准
- `.claude/rules/testing-contract.md` -- 测试合同
- `.claude/rules/verification-gates.md` -- 验证门禁
- `.claude/rules/commit-and-pr.md` -- 提交规范
