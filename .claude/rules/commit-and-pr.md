---
description: commit 粒度、Conventional Commits 细则与 PR 证据
---
提交格式为 `type(scope): 简体中文说明`（Conventional Commits）：

- `type` 取 feat/fix/docs/style/refactor/perf/test/build/ci/chore，`scope` 是模块或域的英文短名，必填且小写；术语、命令、路径和 API 名保持英文。
- 按可独立验证的逻辑部分增量提交，只暂存当前任务相关文件，保留其他会话的未提交改动。
- 单独检出任一提交须通过 `docs-check`；按[文档联动表](../../docs/maintainers/WRITING.md#哪些改动要一起写)核对受影响入口，在 [PR 模板](../../.github/pull_request_template.md)中说明行为变化与验证结果。
