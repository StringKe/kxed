# 2026-10-10 本机 target 目录合并与冷构建门禁

本记录收录 `7ff030bd` 的验证：all-features 构建并入默认 `target/`，guide-check、package-consumers 与 `readme-consumer` 以 `CARGO_INCREMENTAL=0` 构建，xtask 不再改写 `PATH` 与 `RUSTUP_TOOLCHAIN`，fuzz nightly 经 `rustup run` 选择工具链。验证前清空了全部构建目录，所以这一轮 gate 是冷构建，耗时与 [本地门禁](../../CONTRIBUTING.md#本地门禁) 耗时表的增量数字不可比。

| 项 | 结论 |
| --- | --- |
| 两组 feature 共用一个 target | 交替 `cargo check` 第二轮起两组都不重编依赖，PASS |
| 一次性清理 | `cargo clean` 删除 5,372,847 个文件共 1.9TiB，另删 `crates/kxed/target` 22G 与 `plugins/seaorm/target` 6.2G |
| 完整 gate | 19 步 PASS；`browser-test` 在冷构建 gate 中 FAIL（`kxedDisclosure` 两项焦点断言、`kxedNotification` 悬停暂停一项），单独重跑 259 项 PASS。首轮 FAIL 不能按重跑结果记为 PASS；按用例代码判断 `kxedNotification` 是时钟竞态（组件在 `init` 时就开始 500ms 计时、之后才悬停，主机繁忙时计时先到），`kxedDisclosure` 两项是辅助函数 `settled()` 只判断读数连续三帧不变、不判断转换是否已经发生，加上 `$nextTick` 聚焦晚于下一步点击；两者都是按用例代码判断，未复现，修正与验证见第 29 轮收口记录 |
| gate 后 target 体积 | `target/` 44G，其中 `target/debug` 35G（incremental 18G），`target/guide-check` 7.5G |
| 未运行 | release（含 package-consumers 与 rustdoc）、`readme-consumer`、`services rounds`、fuzz run；UNKNOWN |

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | `7ff030bd`；验证在提交前的工作区上运行，与该提交的代码一致 |
| 主机 | macOS，arm64，Mac17,6（Apple M5 Max），18 逻辑核 |
| 工具链 | rustc 1.98.1（mise `idiomatic_version_file_enable_tools = ["rust"]`，`rust-toolchain.toml` 生效），fuzz nightly-2026-10-01 |

## 共存实测

同一个 `target/` 里依次运行 `cargo check --locked --workspace --all-targets --all-features`（all）与 `cargo check --locked --workspace --all-targets`（default），统计每轮 `Compiling`/`Checking` 行。

| 轮次 | all | default |
| --- | --- | --- |
| 1 | 181 个 unit，55s | 48 个 unit，37s |
| 2b | 只有 xtask，5s | 0，1s |
| 3 | 0，1s | 0，0s |

- 第 1 轮 default 的 48 个 unit 含 tokio-rustls、reqwest、object_store 等依赖：两组 feature 统一后这些依赖的 feature 集不同，本来就是两个 unit，不是缓存失效。
- 第 2 轮首次运行时 xtask 正在改动、编译失败（exit 101），改完后重跑记为 2b；2b 的 all 只重编了 xtask。
- `cargo check` 只产出 metadata。完整构建（nextest、doctest、smoke 构建）在同一 `target/` 里交替两组 feature 的结果见下面的 gate；本轮没有对完整构建单独做两轮交替计数，UNKNOWN。

## 清理

| 时点 | `df -k /System/Volumes/Data` 已用 | `df -h` |
| --- | --- | --- |
| 清理前 | 4,303,469,932 KiB | 已用 4.0Ti，可用 3.2Ti |
| 清理后 | 1,565,926,488 KiB | 已用 1.5Ti，可用 5.8Ti |

清理前 `du -sh`：`target/` 1.8T（`target/all-features` 1.0T、`target/debug` 654G、`target/guide-check` 74G、`target/package-consumers` 43G、`target/features` 28G、`target/release` 16G、`target/xtask-probe` 276M），`crates/kxed/target` 22G，`plugins/seaorm/target` 6.2G。`fuzz/target`（70G，nightly 加 ASan）保留。`cargo clean` 墙钟 14 分 52 秒。

## 门禁

`cargo xtask gate` 从空 `target/` 开始，10:51:56 至 11:04:25，在 `browser-test` 停止；单独重跑 `browser-test` 7s PASS；`cargo xtask gate --from browser-bundle` 11:05:01 至 11:08:23 PASS。合计约 16 分钟。

| 步骤 | 结果 | 耗时 |
| --- | --- | --- |
| msrv、fmt、xtask-test、code-shape、manifest-check | PASS | 0s、2s、3s、1s、0s |
| docs-check、advisory | PASS | 23s、7s |
| fuzz-check | PASS | 4s；命令为 `rustup run nightly-2026-10-01 cargo check`，复用 `fuzz/target` 的 nightly 产物 |
| clippy | PASS | 60s |
| test-build、test | PASS | 126s、143s；5,303 个 |
| doctest | PASS | 60s |
| examples-and-guides | PASS | 304s（examples 39s，guide-check 304s） |
| browser-check | PASS | 1s |
| browser-test | FAIL -> PASS | gate 中 `kxedDisclosure` 两项焦点断言与 `kxedNotification` 悬停暂停一项 FAIL（11s）；单独重跑 259 项 PASS（7s）；首轮 FAIL 的原因见摘要表 |
| browser-bundle、browser-assets-clean | PASS | 0s |
| smoke-build | PASS | 140s |
| cluster-smokes | PASS | 26s |
| browser-regression | PASS | 35s |

gate 结束后 `du -sh target` 为 44G。

## 命令

```bash
cargo check --locked --workspace --all-targets --all-features
cargo check --locked --workspace --all-targets
cargo clean
rm -rf crates/kxed/target plugins/seaorm/target
cargo test --locked -p xtask
cargo xtask code-shape
cargo xtask gate --only manifest-check
cargo xtask gate --only docs-check
cargo xtask gate
cargo xtask gate --only browser-test
cargo xtask gate --from browser-bundle
du -sh target
```
