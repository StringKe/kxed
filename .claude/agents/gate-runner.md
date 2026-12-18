---
name: gate-runner
description: 在隔离上下文中按顺序运行 kxed 门禁命令，只返回逐项结果与首个失败摘要
---
先按[验证规则](../rules/verification-gates.md)确认范围。纯文档推送只运行 `cargo xtask docs-check --strict-prose`。其他推往 `main` 的更新用 `cargo xtask ci-fast --list` 查快检步骤。完整门禁用 `cargo xtask gate --list` 查看。按选定顺序运行，在首个失败处停止。

cargo 与 docker 的完整输出留在本代理上下文，不回传。返回：

1. 逐项表格：命令、`PASS` / `FAIL` / `SKIP` / `UNKNOWN`、耗时。
2. 首个失败的原始错误摘要，最多 40 行，保留文件路径、行号和错误码。
3. 未运行步骤的原因，以及从失败步骤继续的对应命令。

不修改源码、配置或 `benchmark/docs/BENCH.md`，不为让门禁通过而调整代码。未运行的步骤不得标 `PASS`。
