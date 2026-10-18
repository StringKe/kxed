# 2026-10-18 本机命名统一第 l 批 17bb7bee 集成后完整 gate、release 定向步骤、真实库轮次与界面走查

| 项 | 结论 |
| --- | --- |
| gate 全部步骤 | PASS：在并入走查修复之前、没有推送的本地提交上逐步一次通过（与 `17bb7bee` 只差三个非 Rust 文件，见「代码与环境」），修复并入后在 `17bb7bee` 上重跑 code-shape、docs-check、browser-regression 与 sdui、fly、plugin-livecell 的 nextest 也 PASS；test 步报 1 个 LEAK，单独复跑 10 次为 0，见 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak) |
| release `deploy-static`、`license`、`package`、`rustdoc` | PASS |
| 三个组提交单独检出的 docs-check 与改动包的 clippy | PASS |
| `--affected fa00727f5` 选出的 25 个轮次（各用第一个后端），mysql 与 tidb 上的 fly 与 auth | PASS：task-sql 报 1 个 LEAK，单独复跑 10 次为 0，见 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak) |
| fly-cluster host 与 partition | PASS |
| ego lite 走查 fly-tenant 中英文，1440、1280 与 375 宽 | FAIL -> PASS：375 宽下顶栏右侧控件多于三项时撑出横向滚动、主题切换被截断，修复并入 `b1ba3aad` |
| `verify-all --only readme-consumer` | UNKNOWN -> PASS：本轮 HEAD 未推送；推送后在 `dc37e698` 上 PASS，见 [readme-consumer 记录](2026-10-18-dc37e698-verify-all-readme-consumer.md) |
| 未运行 | 见「未运行」表 |

## 改动

| 组 | 提交 | 记录 |
| --- | --- | --- |
| L3-evidence-and-docs | `b463c280` fix(docs-check)：验收记录代码身份须在 main 上可达，PASS 格里首跑失败要写出修复后的结论，窄屏断线条按 token 高度让位 | 本记录 |
| L2-auth-redirect-safety | `b1ba3aad` refactor(auth)：站内回跳校验 local_return_path，未登录跳转按 guard 登记登录页，Fly 顶栏只留 topbar_item 并改名 find_member_tenant | 同上；合入时的 L2 是并入「走查修复」之前的本地提交，没有推送 |
| L1-copy-api-shape | `17bb7bee` refactor(livecell)：文案取值收成 PageLanguage 一种参数，事件期校验与首屏结果页先查应用目录，Fly 只经 with_messages 接入文案 | 同上 |
| 文档 | `60f6529c` docs(upgrading)：第 l 批三个新小节回填引入提交 | 本记录 |

## 走查修复

| 问题 | 修复 | 并入 |
| --- | --- | --- |
| 375 宽下 fly-tenant 顶栏右侧有「追加入口、租户切换器、用户菜单、主题切换」四项时，`documentElement.scrollWidth` 为 390，主题切换的「Auto」被截断；中文缺省顶栏的「跟随系统」同样放不下。SDUI `panel.css` 给右侧控件写了 `flex: none`，48rem 断点里的 `flex-wrap: wrap` 因此不起作用 | 48rem 断点里右侧控件改为 `flex: 0 1 auto`、`max-width: 100%` 并靠右，组内放不下时折行；SDUI.md 顶栏一句同步。375、1280、1440 宽的 `scrollWidth` 都等于视口宽 | `b1ba3aad` |
| LIVECELL.md 站内 navigate 一行仍写「未登录得到 HTTP 401」，L2 之后登记了登录页的 guard 是 302 到 `login?return_to=..` | 改为按 primary guard 是否登记登录页区分 302 与 401，链到 AUTH | `b1ba3aad` |

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | 代码身份 `17bb7bee`；工作区干净。gate、release、轮次与 fly-cluster 实际运行在并入「走查修复」之前的本地提交上，它没有推送，不在 main 上，记录里不写它的哈希；main 上没有与它同树的提交，可达的对应提交是 `17bb7bee`，两者只差 `plugins/livecell/sdui/assets/panel.css`、`docs/SDUI.md`、`docs/LIVECELL.md` 三个文件，Rust 代码与 `Cargo.lock` 相同；修复并入后在 `17bb7bee` 上重跑 code-shape、docs-check、browser-regression 与 `kxed-livecell-sdui`、`kxed-livecell-fly`、`kxed-plugin-livecell` 的 nextest，tidb 上的 fly 与 auth 在只多 `docs/` 的 `60f6529c` 上运行；之后的提交只改 `docs/` |
| 主机 | macOS 27.0，arm64，OrbStack docker；browser-regression 重跑结束时 load average 14.38 9.34 8.11 |
| 工具链 | rustc 1.98.1，cargo-nextest 0.9.143；fuzz-check 用 `nightly-2026-10-01` |
| 服务 | 仓库根 `compose.yaml` 的 `pg`、`mysql`、`redis`、`tidb`、search profile、`task-redis`、`task-valkey`、`rustfs`，redis-cluster 与 redis-sentinel 由轮次自己起停；用完按服务名 `docker compose stop`，`gw-*` 容器未动 |
| 走查 | ego lite TaskSpace 56，页面 `p1` 复用；fly-tenant 用本地 SQLite 库与 `db seed`，另用 `fly tenant create` 与 `fly member add` 让 alice 属于 22 个租户，会话失效用 `fly user password alice --force` 触发；「应用目录覆盖」与「`topbar_item` 追加入口、自定义顶栏」两项在 fly-tenant 上临时加了 3 个 FTL 覆盖键（en 的 `sdui-rule-required` 与 `livecell-failure-forbidden`，zh-CN 的 `livecell-failure-forbidden`）与按环境变量切换的两种 `topbar_item` 写法，走查后还原，未入库 |

## 结果

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| `cargo xtask gate --only <step>`：msrv、fmt、xtask-test、code-shape、manifest-check、docs-check、advisory、fuzz-check | PASS | xtask-test 709 个；修复并入后 code-shape 5021 个文件、docs-check 46 条规则 71s；advisory 8s；fuzz-check 8s |
| 同上：clippy、clippy-default、clippy-backends、test-build | PASS | 29s、22s、5s、76s |
| 同上：test | PASS | 6535 个 PASS、394 个 skipped，98s；nextest 点名 1 个 LEAK，见 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak) |
| 上一行点名的 LEAK | LEAK | `kxed-fabric` 的 `session::tests::presence::stored_routes_do_not_retain_the_frame_buffers_their_uids_arrived_in`，见 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak) |
| 上一行的用例单独运行 10 次（`--stress-count 10`） | PASS | 0 次 LEAK，见 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak) |
| 同上：doctest | PASS | 48s |
| 同上：examples、guide-check | PASS | 15s、90s |
| 同上：browser-check、browser-test、browser-bundle、browser-assets-clean、browser-regression | PASS | 首轮 browser-regression 60s，`MORPH_RATIO 5.44 limit 8 p99 2.20ms`，没有记 load average；修复并入后在 `17bb7bee` 上重跑 79 个用例 77s，`MORPH_RATIO 5.53 limit 8 p99 2.30ms`。`runtime.js` 是 130,849 B（`git cat-file -s` 取入库产物） |
| 同上：smoke-build、cluster-smokes | PASS | 91s；cluster-smokes 26s |
| 修复并入后 `cargo nextest run -p kxed-livecell-sdui -p kxed-livecell-fly -p kxed-plugin-livecell --all-features` | PASS | 1462 个 |
| `cargo xtask release --only <step>`：deploy-static、license、package、rustdoc | PASS | 15s、1s、154s（28 个 crate）、241s；deploy 与示例二进制名没有变化，deploy-template 不需要 |
| 单独检出 `b463c280`：docs-check；`kxed-livecell-sdui`、`xtask` 的 clippy（`--all-targets --all-features -D warnings`） | PASS | 中间提交单独检出 |
| 单独检出 `b1ba3aad`：docs-check；`kxed-core`、`kxed`、`kxed-example-fly-tenant`、`kxed-plugin-auth`、`kxed-livecell-fly`、`kxed-plugin-livecell`、`kxed-livecell-sdui`、`xtask` 的 clippy | PASS | 同上 |
| 单独检出 `17bb7bee`：docs-check；`kxed`、`kxed-example-fly-tenant`、`kxed-livecell`、`kxed-livecell-fly`、`kxed-plugin-livecell`、`kxed-livecell-sdui`、`xtask` 的 clippy | PASS | 同上 |
| `cargo xtask services rounds --affected fa00727f5 --list` | 25 个轮次 | `crates/core/src/lib.rs` 变化选中全部轮次 |
| `services rounds --sql pg --only <round>`：auth、auth-sql-pause、auth-sql-blackhole、fly、session-sql、seaorm、resident-sql、plugin-stack、session、redis、security-shared、notify、search-db、search-sync | PASS | 8s、15s、12s、11s、16s、14s、37s、17s、6s、5s、3s、12s、12s、31s |
| 同上：task-sql、task-sql-pause、task-sql-clock、task-sql-blackhole、event-durable | PASS | 83s、55s、7s、11s、48s；task-sql 390 个用例，nextest 点名 1 个 LEAK，见 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak) |
| 上一行点名的 LEAK | LEAK | `kxed-task` 的 `storage::sql::transaction::tests::settlement::an_abandoned_finish_frees_its_connection_after_one_continuation_and_one_release_probe`（pg），见 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak) |
| 上一行的用例在 pg 上单独运行 10 次（`--stress-count 10`） | PASS | 0 次 LEAK，见 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak) |
| 同上：search-engines、redis-cluster、redis-sentinel | PASS | 47s、57s、64s |
| `--kv redis --only task-kv`、`--kv redis --only cache` | PASS | 339s、17s |
| `--s3 rustfs --only upload-s3` | PASS | 18s |
| `--sql mysql --only auth`、`--sql mysql --only fly` | PASS | 11s、19s；L2 改了认证层跳转与 `AccountService::tenants_capped` 的 SeaORM 查询 |
| `--sql tidb --only fly`、`--sql tidb --only auth` | PASS | 29s、25s；在 `60f6529c` 上运行 |
| `cargo xtask fly-cluster host` | PASS | C3 N=1 与 N=3 |
| `cargo xtask fly-cluster partition`，`KXED_FLY_CLUSTER_NETFILTER_IMAGE=kxed-test-netfilter:local` | PASS | 单机 docker，368s |

上面各轮次与 fly-cluster 的输出里，除点名的两条外没有 LEAK。

## 界面走查

| 项 | 结果 | 说明 |
| --- | --- | --- |
| 未登录深链接 302 到登录页，登录后回原页 | PASS | 英文 1440 宽 `/t/acme/orders` 302 到 `/account/login?return_to=%2Ft%2Facme%2Forders`，alice 登录后回到该页；中文 375 宽 `/t/globex/orders/create` 同样回到原页并进入 Globex；`Accept: application/json` 的同一请求仍是 401 |
| `return_to` 恶意值回落站内 | PASS | 登录页的 `/%09/evil.example`、`//evil.example`、`/%5Cevil.example`、`https%3A%2F%2Fevil.example` 与 CRLF 注入都落到 `/t/acme/orders`；切换确认页、退出确认页与账户页带 `/%09/evil.example`、`//evil.example`、`https://evil.example` 时「Back to panel」都指向 `/t/acme/orders` |
| 会话失效后打开切换确认页、退出确认页与账户页 | PASS | 英文与中文各一次，三个页面都转到 `/account/login?return_to=<原页>`，中文页面标题「登录」 |
| `topbar_item` 追加入口与缺省菜单并存 | PASS | 1440 宽「Help center」左边界 1192px，租户切换器 1279px，用户菜单 1381px |
| 自定义顶栏保留返回原页 | PASS | `without_account_menu()` 加 `topbar.account_menu(ctx)` 组合后，切换、账户与退出链接都带 `return_to=%2Ft%2Facme%2Forders%3Fpage%3D1` |
| 顶栏租户切换器上限 | PASS | 22 个租户时列当前租户加 4 个与「View all tenants」，中文为「查看全部租户」 |
| 账户页租户列表上限与搜索 | PASS | 列 20 个并提示「Only the first 20 tenants are listed. Search to find the others.」；搜 `stark` 只剩「Switch to Stark」；中文 375 宽搜「Extra Tenant 1」列 8 个，无横向滚动 |
| Fly 表单提交后字段错误随应用目录 | PASS | 应用 en 覆盖 `sdui-rule-required` 后，新建页漏填订单编号提交得到「APP-EN Reference must be filled」；zh-CN 没有覆盖，得到内置的「订单编号不能为空」 |
| 首屏结果页文案随应用目录 | PASS | 打开非成员租户 `/t/nobody/orders` 得到 403 结果页，标题在 en 与 zh-CN 下分别是应用写的「APP-EN no entry」「APP-ZH 禁止进入」，说明与出口按钮仍是内置文案 |
| 375 宽断线条与通知栈不盖顶栏（不支持 anchor 的回退） | PASS | 注入 `anchor-name: none` 与 `position-anchor: none` 后 SIGSTOP 服务并提交新建：42s 后断线条在 654-728px，标题与说明各一行、说明省略；通知栈里「The action did not complete」在 466-642px，与断线条不相交；顶栏在 68-104px，用户菜单按钮中心命中自身。`offline-notice.css` 已不用 anchor，走查浏览器是 Chromium 内核的 ego lite，注入只是把 anchor 能力关掉模拟不支持它的浏览器 |
| 375 宽顶栏不出现横向滚动 | FAIL -> PASS | 四项右侧控件时 `scrollWidth` 390、主题切换被截断，修复并入 `b1ba3aad` 后 375、1280、1440 宽 `scrollWidth` 等于视口宽，右侧控件在 375 宽折成两行靠右 |

## 未运行

| 项 | 状态 | 原因 |
| --- | --- | --- |
| `cargo xtask verify-all --only readme-consumer` | UNKNOWN -> PASS | 本轮 HEAD 未推送；推送后在 `dc37e698` 上 PASS，见 [readme-consumer 记录](2026-10-18-dc37e698-verify-all-readme-consumer.md) |
| mysql、tidb 上 fly 与 auth 以外的 SQL 轮次，valkey 上的 task-kv、cache、event-durable | UNKNOWN | `crates/core/src/lib.rs` 只增加再导出，本批没有改 SQL 方言或 Redis 存储，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#first-backend-rounds) |
| tidb 上的 task-sql-pause、task-sql-clock、task-sql-blackhole、resident-sql、auth-sql-pause、auth-sql-blackhole | SKIP | 这些轮次只在 pg 与 mysql 上运行 |
| `cargo xtask release` 的 compose、perf-smoke、deploy-template，部署与 container smoke，完整 verify-all 与 reliability | UNKNOWN | 按本轮时间约束不运行，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#release-and-verify-all) |
| fuzz 回放与变异运行 | UNKNOWN | 本批没有新增解码入口（`local_return_path` 是校验谓词），只运行了 fuzz-check，登记在 [长时间 fuzz](../KNOWN-ISSUES.md#long-fuzz) |
| Linux 上的 LEAK 复核 | UNKNOWN | 本机只有 macOS，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak) |

## 入库复核

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| `cargo xtask docs-check`、`cargo xtask code-shape` | PASS | 在本记录、索引、KNOWN-ISSUES 与故障矩阵入库后的提交 `bae492ff` 上运行：docs-check 46 条规则，code-shape 5021 个代码文件；写入这句的提交只改本记录 |
