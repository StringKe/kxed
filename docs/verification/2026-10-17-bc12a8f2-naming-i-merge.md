# 2026-10-17 本机命名统一第 i 批 bc12a8f2 合入时的定向检查、browser-regression 与 LEAK 复跑

| 项 | 结论 |
| --- | --- |
| 每组合入后的 fmt、工作区 check、受影响包的 clippy、docs-check 与 code-shape | PASS：四组各自通过后才提交，合入时的修正并进各组提交，见「合入修正」 |
| `cargo xtask gate --only clippy-backends`、`cargo test --locked -p xtask` | PASS |
| 定向 nextest | PASS：livecell、fly、sdui、facade 与 I3 改到的后端包都通过；facade 的 residents 报 1 个 LEAK，单独复跑 10 次为 0，见 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak) |
| `browser-regression` | FAIL -> PASS：首跑两条失败，修正并入 `bc12a8f2` 后连跑 6 次 PASS，后 3 次带 `MORPH_RATIO` 读数 |
| fly 轮次 | PASS：pg 与 mysql；tidb 见「未运行」 |
| 第 h 批点名的两条 LEAK | PASS：各单独运行 10 次，没有复现，见 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak) |
| 未运行 | 见「未运行」表 |

## 改动

| 组 | 提交 | 记录 |
| --- | --- | --- |
| I3-naming-residue | `dca045f5` refactor(naming)：收口期限词、对象计数 gauge、错误码与 SDUI size 签名的命名残留 | 本记录 |
| I4-docs-guards | `a7210fdf` feat(xtask)：docs-check 核对纯文本节号引用并按句识别超预算措辞，收尾文档残留 | 本记录 |
| I2-account-and-menus | `e9dba68e` fix(fly)：会话失效的账户表单返回 SignedOut，账户菜单改用 kxedMenu 键盘行为，Resource 校验一次调用完成 | 本记录 |
| I1-runtime-notices | `bc12a8f2` feat(livecell)：runtime 内置提示文案按 page locale 写到 page root，失败通知进通知栈并补仍在等待提示 | 本记录 |

## 合入修正

| 问题 | 修正 | 并入 |
| --- | --- | --- |
| I3 把测试子进程变量登记进 REMOVED，却没有给出现行写法的 UPGRADING 小节，`every_removed_name_has_a_current_section` 失败；`kxed_search_sync_pending{index}` 这种带标签的旧名在 UPGRADING 里被当成现行指标报错 | 新增 `test-child-variables` 小节并登记索引、CHANGELOG 与 `CURRENT_SECTIONS`；旧名去掉标签 | `dca045f5` |
| I4 改写的 CONTRIBUTING 规则表单元格 360 字，超出表格单元的 350 字限制 | 压缩措辞 | `a7210fdf` |
| I2 的 FLY 账户段落 689 字；FLY-GUIDE 与 fly-tenant README 仍写 `run_as` 加 `from_validation` | 拆段；改用 `ResourceError::validate` 并写出 `validate_localized` | `e9dba68e` |
| I1 的失败通知在没有 `body` 的页面替身上先建节点，`page-lifecycle` 与 `post-recovery` 两条单测抛 `document.createElement is not a function` | `show` 与仍在等待提示在没有 `body` 时直接返回，与合入前一致 | `bc12a8f2` |
| I1 新增的冻结用例在整页跳转到 `/notes` 之后才读 `livecell:error`，页内记录已随跳转清空；`MORPH_RATIO` 行用 `console.log` 打印，vitest 不输出通过用例的 console | 跳转前读取并合并；改为写 stdout | `bc12a8f2` |
| I2 在 `/panel` 顶栏加的 `UserMenu` 让 375px 宽的页面横向滚动 6px：顶栏两端一起收缩，右侧主题切换器被挤出视口 | `.kxed-panel-topbar-end` 不收缩，左侧面包屑换行或截断；`UserMenu` 触发器在 40rem 以下只留头像，名字只对读屏可见；SDUI 与 CHANGELOG 同步 | `bc12a8f2` |
| I1 删除的属性、id、class 与 Fly 目录 key 没有登记进 docs-check 的 REMOVED | 21 个旧名登记到 REMOVED 与 `CURRENT_SECTIONS`，指向 `livecell-runtime-notice-copy` | `bc12a8f2` |

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | 代码身份 `bc12a8f2`，工作区干净；四组按 I3、I4、I2、I1 的顺序拣选到 `bc0a7f2c` 之上，各组一个提交 |
| 主机 | macOS 27.0，arm64，OrbStack docker；browser-regression 期间 load average 5.4 到 7.5 |
| 工具链 | rustc 1.98.1，cargo-nextest 0.9.143 |
| 服务 | 仓库根 `compose.yaml` 的 `pg` 与 `mysql`，用完按服务名 `docker compose stop` |

## 结果

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| `cargo xtask gate --only clippy-backends` | PASS | 142s |
| `cargo test --locked -p xtask` | PASS | 694 个 |
| `cargo nextest run --locked -p kxed-livecell -p kxed-livecell-fly -p kxed-plugin-livecell -p kxed-livecell-sdui -p kxed-example-livecell-foundation --all-features` | PASS | 1779 个 |
| `cargo nextest run --locked -p kxed-example-fly-tenant --all-features` 与 `-p kxed --test integration -E 'test(/fly/)'` | PASS | I2 合入时运行，fly-tenant 与 kxed 集成里 11 个 fly 用例 |
| `cargo nextest run --locked -p kxed-plugin-auth -p kxed-core -p kxed-fabric -p kxed-resident -p kxed-plugin-search -p kxed-plugin-notify --all-features` | PASS | 1652 个 |
| `cargo nextest run --locked -p kxed-task -p kxed-presence -p kxed-event --all-features` | PASS | 1083 个 |
| `cargo nextest run --locked -p kxed --all-features` | PASS | 993 个；residents 的 `shutdown_budget_matrix::a_stalled_tcp_handler_is_dropped_by_the_shutdown_signal` 报 LEAK，见 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak) |
| 上一行点名的 LEAK 单独运行 `--test residents --stress-count 10` | PASS | 10 次，没有复现，见 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak) |
| 第 h 批点名的 `kxed` integration `runtime_surface::peer_departure::a_push_only_handler_is_released_after_its_peer_leaves` 单独运行 `--stress-count 10` | PASS | 在 `dca045f5` 上 10 次，没有复现 |
| 第 h 批点名的 `durable_event::backends::sql::a_redone_keyed_transaction_delivers_once` 在 `services env --sql pg` 的子 shell 里单独运行 `--run-ignored only --stress-count 10` | PASS | 在 `dca045f5` 上 10 次，没有复现；`--stress-count` 在 nextest 0.9.143 上可用 |
| `cargo xtask services rounds --sql pg --only fly`、`--sql mysql --only fly` | PASS | 8.8s、18.4s |
| `vp check`、`vp test`（`plugins/livecell/engine`） | PASS | 154 个文件；单测 306 个 |
| `cargo xtask gate --only browser-regression` 首跑 | FAIL -> PASS | 冻结用例读不到 `livecell:error`，`/panel` 的 mobile 用例横向溢出，修正并入 `bc12a8f2`，见「合入修正」 |
| 修正后同上，连跑 6 次 | PASS | 每次 76 个；后 3 次的读数见下节 |

## runtime 体积与 morph 比值

I1 合入后在合并源码上 `vp run bundle`，`runtime.js` 由 129,014 B 变为 130,674 B，占原预算 141,000 B 的 92.7%，越过 [BENCH](../BENCH.md#39-性能面) 的 92% 取值线（129,720 B）。新增的是内置提示文案查找与仍在等待提示，按同一规则重设为 143,000 B，现占 91.4%，`interactions.test.mjs` 与 BENCH 同步。按源模块的归因用合入前后的 `runtime.js` 与 `runtime.js.map`，把 mappings 每一段覆盖的生成字节计入它指向的源文件后两边相减，没有发现重复 helper：

| 模块 | 合入前 | 合入后 | 增量 |
|---|---|---|---|
| `dom/notice-text.ts`（新增） | 0 | 1,232 | +1,232 |
| `extensions/leaving.ts` | 1,493 | 2,026 | +533 |
| `client/failure-notice.ts` | 2,161 | 2,482 | +321 |
| `client/page-session.ts` | 4,822 | 4,959 | +137 |
| `client/expired-notice.ts` | 1,254 | 981 | -273 |
| `dom/interactions.ts` | 7,105 | 6,855 | -250 |
| 其余 10 个模块 | | | -40 |

修正后连跑 3 次的读数（load average 5.4 到 7.5）：

```text
MORPH_RATIO 5.76 limit 8 p99 2.20ms
MORPH_RATIO 6.09 limit 8 p99 2.00ms
MORPH_RATIO 6.13 limit 8 p99 2.00ms
```

## 未运行

| 项 | 状态 | 原因 |
| --- | --- | --- |
| 完整 `cargo xtask gate`、release、verify-all 与 reliability | UNKNOWN | 合入阶段只跑定向检查与 clippy-backends，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#release-and-verify-all) |
| tidb 上的 fly 轮次，以及 I3 测试子进程变量改名涉及的 task-sql、task-kv 轮次 | UNKNOWN | 合入阶段只在 pg 与 mysql 上跑 fly，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#first-backend-rounds) |
| 负载 9 以上 browser-regression 连跑 10 次 | UNKNOWN | 本轮负载 5.4 到 7.5 下只连跑 3 次带读数，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#clock-sensitive-tests-under-load) |
| ego lite 界面走查 | UNKNOWN | 合入阶段没有走查，`/panel` 窄屏溢出由 browser-regression 的 axe 与溢出断言覆盖，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#release-and-verify-all) |
| Linux 上的 LEAK 复核 | UNKNOWN | 本机只有 macOS，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak) |
