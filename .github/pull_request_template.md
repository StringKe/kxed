## Behavior

描述用户可见行为、对应规格和失败语义。

## 受影响合同

- [ ] 已按 `docs/README.md` 的文档职责同步受影响的合同、设计、配置、指南与示例
- [ ] 文档移动后的相对链接、锚点和 `.stdai/standards/` reference 已同步
- [ ] 行为变化不波及任何合同文档

## Evidence

`cargo xtask gate` 在最终 commit 上本地运行一次，下列步骤名与 `cargo xtask gate --list` 一致。首个失败修复后用 `cargo xtask gate --from <step>` 续跑，不手写等价命令。

- [ ] `cargo xtask gate` 全部通过
  - [ ] fmt
  - [ ] xtask-test
  - [ ] code-shape
  - [ ] docs-check
  - [ ] advisory
  - [ ] clippy
  - [ ] test-build
  - [ ] test
  - [ ] doctest
  - [ ] examples-and-guides
  - [ ] browser-check
  - [ ] browser-test
  - [ ] browser-bundle
  - [ ] browser-assets-clean
  - [ ] smoke-build
  - [ ] cluster-smokes
  - [ ] browser-regression

CI 的 `ci.yml` 运行 fmt 到 doctest、examples-and-guides、smoke-build、cluster-smokes 与 release 的 rustdoc 步；browser 各步与 browser-regression 需要 vp 与本机 Chrome，只在本地运行。`deploy.yml` 以 `KXED_DEPLOY_DOCKER=1` 运行 release 的 compose 与 deploy-static 步，并构建 image 跑容器、EC2 与 Compose smoke。`services.yml` 每天运行真实库轮次。

按改动范围另外提供：

- [ ] 发布 crate 或改动部署资产：`KXED_DEPLOY_DOCKER=1 cargo xtask release`，deploy-static 不得出现 SKIP
- [ ] 改动部署拓扑：deploy-verify skill（image、容器、EC2 proxy、Compose 与 kind）
- [ ] 改动持久化或存储适配器：`cargo xtask services rounds` 覆盖受影响的后端轮次
- [ ] 改动 Resident 放置、租约、接管门控或 fence：`kxed-resident-orchestrator`
- [ ] 改动热路径、队列、Fabric 或调度：bench-gate skill 的 release 性能门禁

未执行的项目写明 `UNKNOWN` 和补齐条件。需要留档的运行结果写入 `docs/verification/`，包含 revision、环境和原始输出；验收规范不追加流水账。测试通过不能替代生产网络、controller condition 或云负载均衡器证据。
