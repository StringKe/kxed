# 2026-10-18 本机命名统一第 k 批 7ec720c0 合入时的定向检查、真实库轮次、fly-cluster 与 LEAK 复跑

| 项 | 结论 |
| --- | --- |
| 每组合入后的 fmt、工作区 check、受影响包的 clippy、docs-check 与 code-shape | PASS：三组各自通过后才提交，合入时的修正并进各组提交，见「合入修正」 |
| `cargo xtask gate --only clippy-backends`、`cargo test --locked -p xtask` | clippy-backends PASS；xtask 单测 FAIL -> PASS，修正并入 `6cecc2fb` |
| 定向 nextest | PASS：i18n、livecell、sdui、fly、plugin-livecell 与 facade 2844 个，resident 300 个 |
| 真实库轮次 | PASS：pg、mysql 与 tidb 上的 fly，tidb 上的 auth |
| fly-cluster | PASS：host 段与 partition 段 |
| 待复跑的 LEAK 用例 | PASS：18 条各单独运行 10 次，没有复现，见 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak) |
| 未运行 | 见「未运行」表 |

## 改动

| 组 | 提交 | 记录 |
| --- | --- | --- |
| K3-naming-and-evidence | `ef6fe9ce` refactor(stat)：stat 与 Resident 快照计数字段改用 gauge 名词，docs-check 新增 fly_ 码与故障矩阵最新性检查 | 本记录 |
| K1-copy-lookup-and-notifications | `6cecc2fb` fix(livecell)：内置文案统一为应用目录优先的一种查找顺序，通知关闭键同规则，窄屏断线时通知栈停在断线条上方 | 本记录 |
| K2-fly-account-flow | `7ec720c0` feat(fly)：账户流程顶栏追加、确认页返回原页、登录回原地址、单租户直进，挑战失效改名 ChallengeInvalid | 本记录；本记录各项运行时 K2 是未推送的本地提交，比 `7ec720c0` 少收口走查的两项修复，见[第 k 批记录](2026-10-18-1e886bc9-naming-k.md#走查修复) |

## 合入修正

| 问题 | 修正 | 并入 |
| --- | --- | --- |
| K1 新增的 `livecell-builtin-copy-lookup` 小节不在 UPGRADING 主题表里；K1 登记进 REMOVED 的短语没有现行小节，`every_removed_name_has_a_current_section` 失败 | 主题表补登；`CURRENT_SECTIONS` 补一行 | `6cecc2fb` |
| `Panel::build_catalog` 对应用为 en 或 zh-CN 写的同名 key 仍报 `Duplicate`；Fly 事件里的通知、mount 期页头与错误走 `Builtin::text`，拿不到应用目录 | 新增 `I18n::shared_catalog`、`MountCtx::catalog`、`Builtin::text_in` 与 `BuiltinMessage::text_in`，Fly 页面在 mount 时记下目录；`localized_message` 多收目录参数；`build_catalog` 用 `override_sources`，应用 FTL 之间的重复定义仍报错；SDUI 限制表删去对应一行，FLY、LIVECELL、GLOSSARY、UPGRADING 与 CHANGELOG 同步，补两条用例 | `7ec720c0` |
| K2 没有登记 `AccountLinks` 两个旧字段名 | 以 `AccountLinks::sign_out`、`AccountLinks::switch_tenant` 的限定写法登记，不会误报 SeaORM 的 `switch_tenant` 方法 | `7ec720c0` |
| K2 的 AUTH 与 FLY 各有一段超过 600 字 | 拆段 | `7ec720c0` |
| K2 新增的 `tenant_submit` 用例按 `name` 后紧跟 `value` 断言属性顺序，实际输出带 `type="hidden"`；`landing` 用例在打开 Livecell 页面后丢了登录 cookie：测试 Browser 只存一个 cookie，Livecell 的 session cookie 把它覆盖 | 断言按实际属性顺序；测试 Browser 按 cookie 名合并 | `7ec720c0` |

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | 收口身份 `7ec720c0`；工作区干净。三组按 K3、K1、K2 的顺序拣选到 `534b937e` 之上，各组一个提交，K3 与 K1 即 main 上的 `ef6fe9ce` 与 `6cecc2fb`；K2 当时是未推送的本地提交，收口时并入走查的两项修复后成为 `7ec720c0`。`fuzz-check`、`kxed-resident` 与 `kxed-smoke` 的 stat 用例在 K3 合入时的树（等于 `ef6fe9ce`）上运行；`vp test` 在 K1 合入时的树（等于 `6cecc2fb` 少 `CURRENT_SECTIONS` 一行）上运行；fly-cluster partition 与修正后的 xtask 单测在 `6cecc2fb` 加本地 K2 上运行；其余各项在补上 `CURRENT_SECTIONS` 这一行之前的同一棵树上运行 |
| 主机 | macOS 27.0，arm64，OrbStack docker |
| 工具链 | rustc 1.98.1，cargo-nextest 0.9.143 |
| 服务 | 仓库根 `compose.yaml` 的 `pg`、`mysql`、`redis` 与 `tidb`，用完按服务名 `docker compose stop` |

## 结果

| 命令 | 结果 | 说明 |
| --- | --- | --- |
| `cargo xtask gate --only clippy-backends` | PASS | 118s |
| `cargo test --locked -p xtask` | FAIL -> PASS | 首跑 `every_removed_name_has_a_current_section` 失败，修正并入 `6cecc2fb` 后在 `6cecc2fb` 加本地 K2 的树上 703 个 PASS，见「合入修正」 |
| `cargo xtask gate --only fuzz-check` | PASS | K3 改了 `fuzz/src/wire.rs` 的样本 |
| `cargo xtask gate --only guide-check` | PASS | K2 改了 FLY-GUIDE |
| `cargo nextest run --locked -p kxed-i18n -p kxed-plugin-i18n -p kxed-livecell -p kxed-livecell-sdui -p kxed-livecell-fly -p kxed-plugin-livecell -p kxed --all-features` | PASS | 2844 个 |
| `cargo nextest run --locked -p kxed-resident --all-features` 与 `-p kxed-smoke -E 'test(/stat/)'` | PASS | 300 个与 2 个 |
| `vp test`（`plugins/livecell/engine`） | PASS | 307 个 |
| `cargo xtask services rounds --sql pg --only fly`、`--sql mysql --only fly`、`--sql tidb --only fly` | PASS | 9.2s、18.8s、28.7s |
| `cargo xtask services rounds --sql tidb --only auth` | PASS | 首跑没有启动 `redis`，`shared_redis_account_login_counts_the_source_in_redis` 连不上；启动后 10.9s |
| `cargo xtask fly-cluster host` | PASS | C3 N=3 |
| `cargo xtask fly-cluster partition`，`KXED_FLY_CLUSTER_NETFILTER_IMAGE=kxed-test-netfilter:local` | PASS | 在 `6cecc2fb` 加本地 K2 上运行 |
| 待复跑 LEAK：`kxed-task` integration 的 4 条、`kxed-example-full-backend` 的 1 条、`kxed-plugin-redis` 与 `kxed-presence` 各 1 条、`kxed` macro_ui 的 1 条，按 KNOWN-ISSUES 的命令各 `--stress-count 10` | PASS | 8 条各 10 次，没有复现，见 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak) |
| 待复跑 LEAK：event-durable 的 pg 两条与 mysql 一条，task-sql 的 mysql 三条（含 `faults::blackholed::` 两条），task-sql lib 的 pg 两条、mysql 一条与 tidb 一条，在 `services env` 的子 shell 里各 `--stress-count 10` | PASS | 10 条各 10 次，没有复现，见 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak) |

## 未运行

| 项 | 状态 | 原因 |
| --- | --- | --- |
| 完整 `cargo xtask gate` | UNKNOWN -> PASS | 合入阶段只跑定向检查与 clippy-backends；收口时逐步运行 PASS，见 [第 k 批记录](2026-10-18-1e886bc9-naming-k.md) |
| release、verify-all 与 reliability | UNKNOWN | 合入阶段没有运行，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#release-and-verify-all) |
| `browser-regression` 与 ego lite 界面走查 | UNKNOWN -> PASS | 合入阶段没有浏览器证据；收口时 browser-regression PASS，走查发现的两个问题修复并入 K2，推送的 K2 是 `7ec720c0`，见 [第 k 批记录](2026-10-18-1e886bc9-naming-k.md) |
| `cluster-smokes` | UNKNOWN -> PASS | 合入阶段只单独运行了 `kxed-smoke` 的两条 stat 用例；收口时 PASS，见 [第 k 批记录](2026-10-18-1e886bc9-naming-k.md) |
| 其余后端上的真实库轮次 | UNKNOWN | 只跑了 fly 与 tidb 上的 auth，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#first-backend-rounds) |
| Linux 上的 LEAK 复核 | UNKNOWN | 本机只有 macOS，登记在 [KNOWN-ISSUES](../KNOWN-ISSUES.md#nextest-leak) |
