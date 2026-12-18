## 变更与影响

说明影响哪个入口、原来的结果、修改后的结果和失败时的恢复方法。修复问题时给出可复现的输入。破坏性改动附迁移与回退步骤，更新 `CHANGELOG.md`。

## 文档

按 `docs/maintainers/WRITING.md` 的联动表列出同步更新的文件，注明读者从哪里能找到新行为。没有文档影响时说明原因。

- 新增或调整特性时，核对 `docs/reference/CAPABILITIES.md`、插件手册、配置默认值和运行时开关。
- 接口或错误行为变化时，附教程或示例中能复现结果的步骤。标明需要当前源码还是已发布包。
- 移动页面或标题后检查目录、引用与锚点。

## 验证

附提交版本和验证环境。缺少条件的检查标为 `UNKNOWN`，写清影响与补验条件。

| 命令或操作 | 结果 | 实际观察和原始记录位置 |
| --- | --- | --- |
|  |  |  |

按 `AGENTS.md` 填写实际运行的推送检查。纯文档列出严格文档检查结果。代码改动列出格式检查、直接改动包的编译结果和受影响用例。下列项目按改动范围填写。

- 需要完整门禁时，列出 `cargo xtask gate` 的结果。用 `--list` 查步骤，修复后用 `--from <step>` 继续。
- 发布包或部署资产变更另跑 `KXED_DEPLOY_DOCKER=1 cargo xtask release`，确认 `deploy-static` 没有跳过检查。
- 拓扑变更附镜像、代理、Compose、kind 和目标环境的运行证据。
- 存储变更附 `cargo xtask services rounds` 对应后端的结果。
- Resident 放置、租约、接管或 fence 变更附 `kxed-resident-orchestrator` 结果。
- 热路径、队列、Fabric 或调度变更附 release 性能对照。
