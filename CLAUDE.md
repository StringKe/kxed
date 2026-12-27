# kxed

kxed 将 HTTP、WebSocket、TCP、UDP、后台任务、定时调度、事件和常驻实体装配到同一个 Rust 应用。单进程与集群复用业务 API，成员发现、节点标识和实例放置留在内部 Fabric。需要跨应用通信时显式接入 [Mesh 插件](crates/plugins/docs/MESH.md)。

| 要确认的事 | 阅读入口 |
| --- | --- |
| 源码归属与公开接口 | [仓库布局](docs/maintainers/LAYOUT.md)和[架构参考](.claude/references/architecture.md) |
| 特性与插件接线 | [能力表](docs/reference/CAPABILITIES.md)和[配置参考](.claude/references/configuration.md) |
| Livecell、SDUI 与 Fly | [界面参考](.claude/references/livecell.md) |
| 构建、验证与发布 | [工具链](.claude/references/toolchain.md)、[贡献指南](CONTRIBUTING.md)和[发布流程](docs/maintainers/RELEASING.md) |
| 新增能力或修复后补文档 | [文档联动表](docs/maintainers/WRITING.md#哪些改动要一起写)、[升级指南](docs/how-to/UPGRADING.md)和[示例目录](examples/README.md) |

## 架构与工程原则

- **复用底层、自管业务数据**：应用与插件优先复用框架底座与共享能力，各自独立管理业务表与键前缀；跨应用通信显式走授权接口、事件或 [Mesh 插件](crates/plugins/docs/MESH.md)，禁止直读直写对方库、缓存或私有文件。
- **应用之间互相反哺**：新增或修改通用能力时对照真实消费者调用与失败样例，共用逻辑沉淀到共享能力、契约样例或项目规则，并验证受影响的消费者。
- **应用反哺框架**：使用 `kxed` 遇通用缺口时带最小复现与回归用例回到 `kxed` 解决，不在业务应用层打私有补丁或绕过框架。
- **统一访问层与能力检查**：后端差异通过统一 trait 与显式能力探测表达，不支持的操作在执行前明确报错或按契约降级，不静默忽略。
- **Layer 顺序与仅幂等重试**：按「单次超时在内、重试在外、全局预算封顶」分层，仅对确认幂等操作做有界抖动指数退避重试，确认未知或非幂等超时不自动重发。
- **零拷贝与流式有界并发**：大载荷与重启恢复走流式分块、单缓冲复用与有界通道/并发，CPU 或阻塞 I/O 卸载至专用线程池，热路径消除冗余克隆与双重遍历。
- **显式完成与失败清理**：写句柄、临时文件、租约与并发名额须经显式完成才算生效，提前取消、毒化或写失败时在 `Drop` 或错误路径兜底清理。

## 关键约束

- 所有 `cargo` 命令带 `--locked`；改动根 `Cargo.lock` 后同步执行 `cargo xtask fuzz lock` 并提交 `fuzz/Cargo.lock`。
- 完成声明须附当前运行证据；无法执行的检查标 `UNKNOWN`，静态阅读或历史结果不证明当前 HEAD。
- 提交/推送钩子与远端 CI 规则见[代理协作约定](AGENTS.md#提交和推送检查)，新检出先运行 `cargo xtask hooks install`。
- 行为变化同步更新合同、教程、示例与 `CHANGELOG.md`；文档仅维护简体中文版，不跨文档复制细节。
- 预发布阶段禁止堆积向后兼容包袱：升级 API、配置或协议时直接替换并删除旧路径，不保留 `#[deprecated]` 别名、双轨字段或兼容垫片（除非明确经用户批准用于跨发版平滑切换）。
- 依赖优先成熟通用库，按维护状态、传递依赖规模与锁文件复用度取舍。

## 完成前验证

只改文档时按[写作手册](docs/maintainers/WRITING.md#验证)检查文档和可执行示例。改动代码或可执行配置时，除定向行为测试外至少运行以下两项。

```bash
cargo test --locked -p xtask
cargo xtask code-shape
```

完整门禁见 `.claude/rules/verification-gates.md`。规则文件分为两类：

常驻加载（无 `paths:`，每轮自动加载）：

- `.claude/rules/commit-and-pr.md` -- 提交规范与文档联动
- `.claude/rules/testing-contract.md` -- 测试合同、有效性、loom 与时序
- `.claude/rules/verification-gates.md` -- 门禁纪律、真实库轮次与证据词汇

按 `paths:` 自动按需加载：

- `.claude/rules/code-shape.md` -- 代码形状与注释约束
- `.claude/rules/dependency-direction.md` -- 依赖方向与所有权边界
- `.claude/rules/livecell-boundary.md` -- Livecell 应用边界
- `.claude/rules/plugin-storage.md` -- 插件存储后端标准
