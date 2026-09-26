# xtask

kxed 的仓库自动化 binary。所有命令经 `cargo xtask <command>` 调用，不单独安装。

```bash
cargo xtask help
```

## 命令

| 命令 | 作用 |
|---|---|
| `gate [--from <step> \| --only <step> \| --list]` | 按固定顺序执行完整门禁，在失败处停止并支持续跑 |
| `code-shape` | 形状门禁：扫 Git 已跟踪且未忽略的代码文件，单文件超过 350 物理行或连续注释块超过 3 行即失败 |
| `compose-contract` | 校验 `deploy/compose` 的五种拓扑：`n1`、`nginx`、`caddy`、`split`、`full-stack` |
| `compose-secrets <split\|full-stack>` | 为指定本地 Compose 拓扑准备配置与 secret |
| `package` | 打包产品 crate，并在仓库外编译和运行 facade、直接 crate、Plugin 与 Fly 消费者 |
| `protocol-smoke [options]` | 作为 client 连接已运行的 full-backend 端点（`--http-port`、`--tcp-port`、`--udp-port` 必填），执行 HTTP、WebSocket、业务 TCP、业务 UDP、Task、MapReduce、Cron 与 Event 的 round-trip；不启动被测进程 |
| `full-backend-token [--jwt-key-file <path>] [--user <subject>]` | 签发 full-backend 示例使用的 JWT；不传 `--user` 时签发 operator token，不传 `--jwt-key-file` 时使用本地示例密钥 |
| `default-process-smoke` | 默认 assembly 的单进程启动到退出验证 |
| `livecell-cluster-smoke` | livecell 多进程验证，覆盖跨节点转发与重挂 |
| `task-cluster-smoke` | 共享数据库上的 Task 与 Cron 控制、执行者故障接管和计划延续 |
| `ec2-env-contract` | 校验 `deploy/ec2` 的环境变量契约 |
| `kustomize-contract <overlay>` | 校验 `deploy/k8s` 指定 overlay 渲染结果 |
| `k8s-runtime-prepare <context>` | 准备指定集群 context 的运行验证，使用边界见部署测试指南 |
| `yaml-parse <path>...` | 解析 YAML 并报告语法错误，供其他门禁复用 |

`code-shape` 覆盖源码与 Cargo、YAML、JSON、Dockerfile 等可执行配置。Markdown、lockfile 和生成目录不计入。

## 在门禁里的位置

`cargo test --locked -p xtask` 与 `cargo xtask code-shape` 是任何代码或可执行配置改动前的最低要求。完整门禁顺序见 [贡献指南](../../CONTRIBUTING.md#本地门禁)。

xtask 自身的改动同样受这两道门禁约束。
