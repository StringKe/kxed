---
type: rules
name: commit-and-pr
description: commit 粒度与中文 Conventional Commits 格式
priority: normal
---

commit 使用 Conventional Commits 的中文变体：`type(scope): 简体中文 subject`。

- `type` 和 `scope` 保持英文小写。`type` 取 feat/fix/docs/style/refactor/perf/test/build/ci/chore，`scope` 是模块或域的英文短名，必填。
- subject 和 body 使用简体中文，技术术语、命令、路径和 API 名称保持英文原形。
- 按可独立验证的逻辑部分增量提交，只暂存当前任务相关文件，保护 unrelated dirty work。
