---
type: commands
name: pr-evidence
description: 生成 kxed pull request 需要的行为变化与验证证据描述
---

按当前 diff 和本会话实际执行的命令产出以下结构，不推断未运行的结果：

```markdown
## 行为变化

## 受影响合同

按 docs/README.md 的文档职责列出受影响的合同、设计、配置、教程与示例。文档移动时包含链接、锚点和 reference 的同步。

## 验证

| 命令 | 结果 |
|---|---|

## UNKNOWN

未执行或缺少运行环境的项目，写明影响和解除条件。
```

部分门禁失败时分别列出相关 `PASS` 与无关 `FAIL`，不把整组描述成全绿。

需要长期保留的运行结果在 `docs/verification/` 汇总 revision、环境、命令、指标和判定，不创建原始日志副本。PR 描述说明最终行为与证据，不复述开发过程。
