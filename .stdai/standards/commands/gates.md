---
type: commands
name: gates
description: 按 `cargo xtask gate` 顺序运行 kxed 本地门禁并逐项报告状态
argument_hint: "[min|full|deps]"
---

`min` 只运行最低门禁，`deps` 只运行依赖 advisory 门禁（`cargo xtask gate --only advisory`），`full` 或省略参数运行完整梯。命令与顺序见 `verification-gates` rule。

在首个 `FAIL` 处停止，不继续后续步骤。报告为逐项表格，每项标 `PASS`、`FAIL`、`SKIP` 或 `UNKNOWN`，并给出失败步骤的原始错误摘要。未运行的步骤不得标 `PASS`。

若工作树存在与本次任务无关的改动，先说明它们会进入哪些门禁的输入，不要为了让门禁通过而修改它们。
