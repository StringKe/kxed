# 上线与值班

[操作指南](README.md)

## 按目标环境选手册

| 环境 | 从哪里开始 | 首次上线检查 |
| --- | --- | --- |
| 现有应用 | [打包镜像](../../deploy/PACKAGING.md) | 镜像包含运行时所需的配置目录和资源 |
| 单机多服务 | [Docker Compose](../../deploy/compose/README.md) | 选择拓扑，检查挂载、密钥和端口 |
| Linux 云主机 | [EC2 与 systemd](../../deploy/ec2/README.md) | 用服务账户执行预检，检查进程与日志 |
| 多副本 | [Kubernetes](../../deploy/k8s/README.md) | 核对实例数、共享存储和滚动策略 |
| 指标和告警 | [可观测性](../../deploy/observability/README.md) | 确认采集端能够访问内网运维端口 |

## 进程守护与测试部署选型

本机先用 `./app service show` 查看服务定义。没有 systemd 或 launchd 时可以用 `./app service run` 在前台守护进程。安装、更新和卸载见[命令表](../guide/04-commands.md#内建命令)。

## 上线与扩容核对清单

用实际的可执行文件替换 `./app`。在服务使用的目录、账户和环境中执行命令。

1. 启动前运行 `./app config check`。按报告修正键名、取值或缺少的插件。通过预检后还要检查外部依赖。
2. 把管理端口限制在私网，核对[可信代理与密钥](../../SECURITY.md)。增加副本前按[扩容指南](SCALING.md)切换共享存储。
3. 启动后执行 `./app probe live --wait` 和 `./app probe ready --wait`。仅在就绪检查成功后接入流量。
4. 逐台摘流，按下节预排空任务，确认接替实例就绪后再向旧进程发送 SIGTERM。协议不兼容时按[整批替换](../../deploy/RECOVERY.md#不能滚动的升级)处理。
5. 发布后再查就绪状态并请求一个业务接口。失败时停止切流，检查[常见问题](../guide/troubleshooting.md)和[回退步骤](../../deploy/RECOVERY.md#回退到上一版-binary)。

## 任务排空与恢复

`drain` 访问运行中实例的管理端口。先确认 `server.management.bind` 和目标实例，使用随机端口时可通过 `server.addr_file` 读取绑定结果，也可以用 `--addr HOST:PORT` 指定。主端口只有探针时没有这组控制接口。

| 目的 | 命令 | 观察结果 |
| --- | --- | --- |
| 只看当前状态 | `./app drain --status` | 读取 `draining` 和 `in_flight`，不发起排空 |
| 让目标实例停止领取并等待 | `./app drain --wait --timeout 30s --interval 200ms` | 在途计数归零。超时时先检查剩余工作并复查状态，进程不会自动恢复领取 |
| 中止发布，恢复原实例 | `./app drain --resume` | 再查状态应为 `draining=false`。已经进入停机时返回 409，需要替补实例 |
| 清理脚本容许目标已停机中 | `./app drain --resume --allow-shutting-down` | 将正在停机的 409 按成功退出处理。退出成功不代表恢复领取，脚本须另查就绪实例数 |

`--resume` 不能与 `--status` 或 `--wait` 合用。预排空覆盖核心 Task/Cron 以及全部受控插件的后台批次循环（完整清单见 [`BackgroundDrain` 排空覆盖清单](SCALING.md#backgrounddrain-排空覆盖清单)）；HTTP 摘流、长连接重连和进程退出按[生命周期](../reference/SPEC.md#13-生命周期)另行处理。四种角色拓扑选型与切换见[四种进程拓扑组合与切换](SCALING.md#四种进程拓扑组合与切换)，长任务的检查点与接管见[滚动发布](SCALING.md#多实例长任务滚动发布)。

## 故障判断

- 进程存活但未就绪，检查依赖状态和启动日志。
- 任务积压或连接被拒绝，核对[资源上限](../reference/LIMITS.md)和[监控指标](../../deploy/observability/README.md)。
- 确认接管、断连或磁盘故障后的行为，查[恢复判据](../maintainers/RELIABILITY.md)。
