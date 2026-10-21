# 2026-10-21 本机命名统一第 af 批推送前审查确认的 2 条 medium 修复后定向验证

| 项 | 结论 |
| --- | --- |
| 2 条问题的修复提交 | 见「改动」，每条一个提交 |
| `vp check`、`vp test`、browser-regression | PASS：`vp test` 首跑在 load average 30 下 overlay 一例超时，HEAD `3c19bbc5` 上同样复现，负载降到 8.8 后复跑通过 |
| xtask 测试、code-shape、docs-check | PASS |
| `verify-all --only readme-consumer` | UNKNOWN -> PASS：本轮 HEAD 未推送；推送后在 `2326c811` 上 PASS，见 [readme-consumer 记录](2026-10-21-2326c811-verify-all-readme-consumer.md) |
| 未运行 | 见「未运行」表 |

## 改动

本记录覆盖 `3c19bbc5` 之后的 2 个提交。

| 问题 | 提交 | 修复 |
| --- | --- | --- |
| 排障表对带冲突处理的单行写入给的改法是「exec 后按主键回读」，与 `conflict.rs` 的 `SINGLE_READ_BACK` hint 矛盾 | `ca3a8fd3` docs(seaorm)：排障表按来源分开写 database_backend_unsupported 的改法 | 中英文排障表第 76 行的处理列按来源分开：带冲突处理的单行 `exec_with_returning` 不加冲突处理直接执行并匹配 409，或在 `ctx.transaction(3, \|txn\| ..)` 里先 `find_by_id` 再 `update` 或 `insert`；`TenantInsertMany` 与 `TenantUpdateMany` 的 `exec_with_returning` 改调 `exec`，再用 `Entity::find(&ctx)?` 按条件读回，锚点不变。UPGRADING 的 database-backend-unsupported 小节里 MariaDB 迁移列的同一说法一并改正 |
| Card 头部按 content-box 计算，外框是 45/53/61px，文档写 40/48/56px；浏览器用例没有断言每档高度 | `5ce10063` fix(sdui)：Card 头部按 border-box 计算，外框等于档位 token | `.kxed-card-header` 加 `box-sizing: border-box`，块方向内边距去掉、只留 `padding-inline`，外框正好等于 `--kxed-card-header-height-sm/md/lg`，sm 档内容区 39px 放得下 36px 的 md 按钮。card.css 注释、SDUI.md 尺寸表与 CHANGELOG 改为准确描述（原外框 57/65/73px）；`sizes.test.mjs` 为每档断言头部高度等于用探针元素解析出的 token 值，保留带不带 extra 同高的断言 |

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | 代码身份 `5ce10063`（`5ce10063121ddc87f9357102984c6fbe69b7b51e`），工作区干净，之后只有本记录的提交。code-shape、docs-check、`vp check`、首跑 `vp test` 与 browser-regression 在两个修复提交之前、内容相同的工作区上运行；复跑 `vp test` 与 xtask 测试在提交前后同一内容上运行 |
| 主机 | macOS 27.0，arm64 |
| 工具链 | rustc 1.98.1，vp v0.3.0，Google Chrome 155.0.8059.84 |
| 服务 | 本轮没有起测试服务 |

## 结果

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| `vp check`（`plugins/livecell/engine`） | PASS | 168 个文件格式正确，162 个文件没有 lint 告警 |
| `vp test`（`plugins/livecell/engine`） | PASS | 58 个文件 317 个。首跑 `closing a popover, a menu and a drawer keeps the leave class on until the transition hides the panel` 在 5s 上限超时，当时 load average 30；stash 本轮改动后在 `3c19bbc5` 上同样超时，负载降到 8.8 后复跑全部通过，没有改代码 |
| `cargo xtask gate --only browser-regression` | PASS | 12 个文件 149 个，145s，`MORPH_RATIO 6.31 limit 8 p99 2.50ms`，含每档头部高度等于 token 的断言 |
| `cargo test --locked -p xtask` | PASS | 774 个 |
| `cargo xtask code-shape` | PASS | 5175 个代码文件 |
| `cargo xtask docs-check` | PASS | 47 条规则，121s |

## 未运行

| 项 | 状态 | 原因 |
| --- | --- | --- |
| `cargo xtask verify-all --only readme-consumer` | UNKNOWN -> PASS | 本轮 HEAD 未推送；推送后在 `2326c811` 上 PASS，见 [readme-consumer 记录](2026-10-21-2326c811-verify-all-readme-consumer.md) |
| 完整 `cargo xtask gate`、release、verify-all 与 reliability | UNKNOWN | 按本轮约束只跑定向命令，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#release-and-verify-all) |
| 真实库轮次 | SKIP | 本轮没有改 Rust 代码，seaorm 的改动只在文档 |
| ego lite 界面走查 | SKIP | 界面改动只有 Card 头部高度，已由 browser-regression 的 sizes 用例按 token 值逐档断言 |

## 入库复核

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| `cargo xtask docs-check` | PASS | 在本记录、索引与故障矩阵写定、入库前的工作区上运行，47 条规则，106s。故障矩阵里 Livecell 浏览器命令无结论一格改链到本记录 |
