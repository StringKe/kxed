## 变更与影响

说明用户可见的变化、失败行为和回退方式。破坏性改动附迁移步骤，并更新 `CHANGELOG.md`。

## 文档

按 `docs/maintainers/WRITING.md` 列出同步修改的参考、教程和示例。移动文件或标题时检查引用和锚点。没有影响时说明原因。

## 验证

附提交版本、环境、实际命令、结果和原始输出位置。缺少条件的检查标为 `UNKNOWN`，写清如何补验。

- 在最终提交上运行 `cargo xtask gate`。用 `--list` 查步骤，修复后用 `--from <step>` 继续。
- 发布包或部署资产变更另跑 `KXED_DEPLOY_DOCKER=1 cargo xtask release`，确认 `deploy-static` 没有跳过检查。
- 拓扑变更附镜像、代理、Compose、kind 和目标环境的运行证据。
- 存储变更附 `cargo xtask services rounds` 对应后端的结果。
- Resident 放置、租约、接管或 fence 变更附 `kxed-resident-orchestrator` 结果。
- 热路径、队列、Fabric 或调度变更附 release 性能对照。
