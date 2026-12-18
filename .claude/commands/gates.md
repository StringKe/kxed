---
description: "按 `cargo xtask gate` 顺序运行 kxed 本地门禁并逐项报告状态"
argument-hint: "[min|full|deps]"
---
按参数选检查范围，顺序和执行约束见[验证规则](../rules/verification-gates.md)。

| 参数 | 执行范围 |
| --- | --- |
| `min` | 最低门禁，依次运行 `cargo test --locked -p xtask` 与 `cargo xtask code-shape` |
| `deps` | 只执行 `cargo xtask gate --only advisory` |
| `full` 或省略 | 按 `cargo xtask gate --list` 列出的顺序运行完整门禁 |

工作树有其他会话的改动时，先说明哪些步骤会读取这些文件，保留这些改动。遇到首个 `FAIL` 立即停止，报告原始错误摘要和可继续的步骤。用表格逐项记录命令、耗时与 `PASS`、`FAIL`、`SKIP` 或 `UNKNOWN`。未运行的步骤写明原因，不能标为通过。

交付代码前另跑受影响的行为用例。推送时由[钩子](../../tools/xtask/README.md#推送前快检)按[推送规则](../../AGENTS.md)选择严格文档检查或改动范围内的格式和编译检查。
