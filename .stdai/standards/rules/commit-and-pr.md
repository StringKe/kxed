---
type: rules
name: commit-and-pr
description: commit 粒度与中文 Conventional Commits 格式
priority: normal
---

commit 使用 Conventional Commits 的中文变体：`type(scope): 简体中文 subject`。

- `type` 取 feat/fix/docs/style/refactor/perf/test/build/ci/chore，`scope` 是模块或域的英文短名，必填，均小写。
- subject 和 body 用简体中文，术语、命令、路径和 API 名保持英文。
- 按可独立验证的逻辑部分增量提交，只暂存当前任务相关文件，保护 unrelated dirty work。
- 行为变化与它的合同、教程、CHANGELOG 和 UPGRADING 同一提交落地，单独检出任一提交都要过 docs-check，细则见 `CONTRIBUTING.md`「仓库规则」。
- UPGRADING 引入提交行写不出本提交哈希时写 `Unreleased`，CHANGELOG Unreleased 的破坏性变化条目要链接该小节；一轮的收尾提交统一回填哈希，步骤见 `CONTRIBUTING.md`「文档维护」。
