# Contributing

产品与技术文档按 [文档索引](docs/README.md) 分工。行为改动同步对应合同、指南、示例和部署资产。Plugin SPI 与 SDUI 扩展点分别由 [Plugin 指南](docs/PLUGIN.md) 和 [组件扩展指南](docs/LIVECELL-COMPONENT.md) 定义。

已进入契约的 API、Plugin lifecycle、协议、配置、指标、部署矩阵和退出路径都是当前完成面。确实缺少当前运行证据时使用 `UNKNOWN`，并写清影响与解除条件，不能把功能改写成延后交付。

## 产品边界

- kxed 是普通 Rust backend framework，不是通用 CLI 框架、生成器或独立分布式产品；应用 binary 自带的运维命令见 [运维命令教程](docs/guide/09-commands.md)。
- `kxed` 是官方便利组装，不是强制依赖边界；应用可以直接组合 capability crate、官方 Plugin package 和第三方 Plugin。
- N=1 与 N>1 使用同一源码、binary、facade 和 handler，应用不选择 node identity、工作迁移或选主。
- Fabric 是 Plugin 下方的 runtime substrate，不是 Plugin。启动和退出顺序始终是 `Fabric boot -> Plugin lifecycle -> Plugin shutdown -> Fabric shutdown`。
- Plugin 在注册期 `declare` 依赖、顺序与能力，lifecycle 是六阶段 `build -> start -> ready -> begin_drain -> drain -> shutdown`，三种上下文是 `PluginBuild`、`PluginRun` 与 `PluginStop`。`begin_drain` 与 `drain` 是两轮独立的逆拓扑遍历，整轮 `begin_drain` 返回之后才执行第一个 `drain`；`begin_drain` 只停止接纳，收尾留给 `drain`。cleanup 的子预算从 `PluginStop::total_budget()` 与 `slice(fraction, floor)` 派生，不写死常量。
- `App::new()` 绑定 facade 私有默认 assembly；Presence、Event、Task、Resident、Mailbox 和 Transport 与 custom Plugin 共用 lifecycle。
- 进程能力只从 `server.public.enabled`、`tasks.execution.enabled` 和 `tasks.scheduling.enabled` 派生；部署 preset 不是 Rust API。
- Config Repository 是框架、官方 Plugin 和业务 Plugin 的唯一配置入口，不增加平行的扁平环境变量解析。

## 仓库规则

- `crates/` 是契约内核与 facade，都不实现 Plugin；`capabilities/` 是默认 assembly 无条件注册的 Plugin；`plugins/` 是 optional facade feature 选入的官方集成；`examples/` 同时证明便利组装和 direct package 组合。
- `benchmark/` 直接链接当前产品代码，不保存替代 runtime、传输原型或第二份 lockfile。
- `deploy/compose`、`deploy/ec2`、`deploy/k8s` 和 `deploy/observability` 运行相同 full-backend image。
- 每个代码文件最多 350 个物理行，每个连续注释块最多 3 行；按职责拆成有语义的 module，不使用数字分片绕过门禁。Rust 的 `///` 与 `//!` 里 fenced 代码块（两行 ``` 之间，含这两行）是可编译示例，不计入 3 行，围栏外的散文仍按同一块累计。`third_party/` 下的上游补丁 crate 与 `*/assets/vendor/` 下逐字节等于上游发布物的浏览器构建不受这条审计，vendor 校验值记在同目录 README。
- `cargo xtask code-shape` 通过时在 `NOTE:` 行之后按行数从多到少列出 340 到 350 行的代码文件，只作提示，不改退出码：改这些文件前先规划按职责拆出的 module。
- `cargo xtask code-shape` 同时拒绝共享测试期限的副本：`EVENT_LIMIT`、`STORAGE_SETTLE`、`UNTESTED_LEASE`、`UNTESTED_DEADLINE` 只在 `crates/core/src/testing/limits.rs` 定义一次，测试经 `kxed_core::testing` 或 `kxed::testing` 引用，不写 `Duration::from_secs(55)` 字面量。路径含 `tests` 目录的文件还不能写与这四个期限同值的 `const Duration`（改名副本），也不能写 `timeout(Duration::from_*(..), settled(..))`；其余位置的单测不在这两条的扫描范围。
- 测试文件（路径含 `tests` 目录，或文件名是 `tests.rs`、以 `_tests.rs` 结尾）里还不能用秒级字面量（`Duration::from_secs(..)` 或不小于 1000 的 `Duration::from_millis(..)`）写 `let` 绑定的 `Instant::now() + ..` 轮询期限，也不能把它作为裸 `timeout(` 与 `.recv_timeout(` 的第一个实参，或写进 `connect_timeout(` 的实参与 `set_read_timeout(Some(..))`、`set_write_timeout(Some(..))`；同类文件里 `.elapsed()`，或由 `let x = ...elapsed()` 赋值的变量，不能用 `<`、`<=` 与字面量 `Duration` 比较，亚秒值同样拦，`while` 条件除外：等待事件用 `EVENT_LIMIT`，上界用 `geometric_midpoint`，刻意的窗口提成具名 const；生产文件里的内联 `#[cfg(test)] mod tests` 按文件无法与运行时代码区分，不在扫描范围。
- `cargo xtask code-shape` 还核对模块布局：`<module>.rs` 与含 `.rs` 的同名目录并存时失败，有子模块的职责改用 `<module>/mod.rs`（`lib.rs`、`main.rs`、`build.rs` 与包目录 `tests/`、`benches/`、`examples/`、`src/bin/` 下 cargo 自动发现的入口除外）；`#[path = ".."]` 之后声明的模块名必须等于目标文件名，目标是 `mod.rs` 时等于其目录名，`#[path]` 只用于让多个测试二进制共享同一文件，不用来给模块改名。
- xtask 不依赖 facade，两边共用的实现各放一份时登记在 `tools/xtask/src/code_shape/copies.rs`，`cargo xtask code-shape` 要求每组逐字节相同；目前只有冻结判定 `crates/kxed/src/testing/freeze/stop.rs` 与 `tools/xtask/src/support/freeze/stop.rs` 一组。
- `cargo xtask code-shape` 还按编译目标核对 Task 名与 Event 名（`tools/xtask/src/code_shape/wire_names.rs`）：从 cargo 自动发现的每个目标入口（`src/lib.rs`、`src/main.rs`、`src/bin/`、`tests/`、`examples/`、`benches/`）沿 `mod x;` 与 `#[path]` 收集文件，lib 之外的目标另算上同包 lib 里不带 `#[cfg(test)]` 的模块文件（不展开 cfg，内联的 test 块与 feature 互斥的模块照常计入）；同一个目标里 `#[task]` 的名字与别名、或 `#[event]` 的名字（显式 `name` 或类型名）出现两次时失败，指出两处声明的文件与行号，因为这样的二进制里每次 `App::start` 都失败。检查只看本包的文件，不跨 workspace crate：目标经 Cargo 依赖链接的其他 crate（如应用依赖的 capability 或 plugin 里声明的 `#[task]`）不计入，跨 crate 的重名仍由 `App::start` 拒绝。专门断言重名被拒的用例文件登记在该模块的 `REJECTION_TESTS`，只放行同一文件内的重名。
- `cargo xtask code-shape` 还核对 Livecell、SDUI 与 Fly 组件 CSS 只读设计 token（`tools/xtask/src/code_shape/css_tokens.rs`），并拒绝数学函数里无单位 token 与长度相加减（`css_calc.rs`，无单位 token 从 `tokens.css` 与 `motion.css` 的取值推导）：规则与例外写在 [SDUI 的 CSS token 检查](docs/SDUI.md#css-token-检查)，新增组件 CSS 照 [新组件检查清单](docs/SDUI.md#新组件检查清单) 取 token。
- 根 `Cargo.lock` 是唯一依赖锁，例外是 nightly 独立 workspace `fuzz/`：`fuzz/Cargo.lock` 由 `cargo xtask fuzz lock` 从根锁派生，共有包的版本与来源必须与根锁一致。改根锁时同时运行 `cargo xtask fuzz lock` 并提交 `fuzz/Cargo.lock`，否则 gate 的 `fuzz-check` 失败。
- 根 `Cargo.toml` 的 `[workspace.lints]` 设 `unsafe_code = "deny"` 与 rustdoc `broken_intra_doc_links = "deny"`，每个 crate 用 `[lints] workspace = true` 继承。生产代码确实需要 FFI 的位置用 `#[allow(unsafe_code)]` 只放开该 item，并用一行注释写明标准库为什么没有安全封装；测试与 benchmark 里的 libc FFI 和实现 `GlobalAlloc` 的计数分配器可以用 `#![allow(unsafe_code)]` 整文件放开，同样写明原因。
- 代码注释和 rustdoc 使用简体中文，只解释 WHY；技术术语、命令和 API 名称保持 English。
- 保护 unrelated work，不重写他人变更。提交使用 Conventional Commits 中文变体 `type(scope): 简体中文 subject`：`type` 取 feat/fix/docs/style/refactor/perf/test/build/ci/chore，`scope` 为模块或域的英文短名且必填，均小写；subject 与 body 用简体中文，术语、命令、路径和 API 名保持 English。按可独立验证的逻辑部分增量提交。
- 改变行为的提交自带它的文档：受影响的合同与教程（SPEC、CONFIGURATION、`docs/guide/` 及 `docs/en/` 对应篇）、CHANGELOG 条目和 UPGRADING 小节与代码放进同一提交，每个提交单独检出后都能通过 `cargo xtask docs-check`。一轮的收尾提交只把本轮引入提交行的 `Unreleased` 换成哈希，不补写合同，做法见「文档维护」末段。commit subject 按实际行为描述改动；验证记录的代码身份写实际被检查的那个提交。

## 模块所有权与阅读顺序

每个目录与 crate 的职责、依赖方向和测试归属只在 [仓库布局](docs/LAYOUT.md) 维护；改动前先在那里确认要改的行为归哪个 crate，不在 facade 里复制能力实现。每个主题的主参考文档见 [细节归属](docs/README.md#细节归属)：框架配置键在 [配置参考](docs/CONFIGURATION.md)，官方 plugin 的配置键在各自 README 的键表，Task、Event 与 Resident 的合同是 [SPEC](docs/SPEC.md)。

第一次接手按这个顺序读：[运行模型](docs/MODEL.md) -> [上手教程](docs/guide/README.md) 的前四篇 -> [仓库布局第 1 节](docs/LAYOUT.md#1-分层和依赖方向)的依赖方向 -> `crates/core/src/plugin` 的 Plugin lifecycle -> `crates/kxed/src/app` 与 `crates/kxed/src/assembly` 的启动与默认组装 -> 要改的子系统，按 [维护与交接](docs/README.md#维护与交接) 的子系统顺序继续 -> 本文的「本地门禁」。改门禁本身从 `tools/xtask/src/gate` 读起。

## 文档维护

每类细节的主参考见 [细节归属](docs/README.md#细节归属)。README 保留用途、最短接入和导航；设计解释机制与选择理由；配置和 API 细节只在主参考文档维护（plugin 配置键的主参考是该 plugin README），别处写名字加链接。教程每篇先给能运行的完整工程，再写操作与预期结果，某次测试结果单独存入 `docs/verification/`。不得把工作日志、修订过程或未采用方案追加进产品文档。

验收记录按被验证代码所在的提交命名：文件名写 `YYYY-MM-DD-<提交前 8 位>-<主题>.md`，主题用小写 kebab，记录里的「代码身份」写同一个提交。在未提交的工作区上运行的验证，等改动提交后、记录入库前，把文件名与代码身份改成包含这些改动的提交，并确认验证时的工作区与该提交的代码一致（验证之后又改过代码时，重跑受影响的项）；不写「基线加未提交改动」。`cargo xtask verify-all` 拒绝不干净的工作区，它写的记录天然符合，`--allow-dirty` 的运行在代码身份里写明。新记录登记到 [验收记录索引](docs/verification/README.md) 里同类记录的那一节，verify-all 全部阶段结束后由 xtask 按运行范围自动登记到对应一节。

移动或拆分文档时同步目录入口、相对链接、标题锚点、PR 模板和 `.stdai/standards/` reference。带 stdagent marker 的文件只通过源生成。仓库只启用 `claude-code` 与 `codex`；改源后执行 `stdagent sync --strict`、`stdagent status` 和 `stdagent budget --rendered`。`stdagent` 由 mise 从 GitHub 仓库 [StringKe/std-agent](https://github.com/StringKe/std-agent) 的 release 安装：`mise use -g github:StringKe/std-agent`，只在修改 `.stdai/standards/` 时需要，不影响 gate。

规则速查，按改动类型对照，细则在本节各段与下面的规则表：

- 改了行为：受影响的合同、教程（含 `docs/en/` 对应篇）、CHANGELOG 与 UPGRADING 小节和代码进同一个提交，引入提交行先写 `Unreleased`。
- 增删公开名字：同步 `docs/SPEC.md` 的 prelude 表或模块表；新概念在 [术语表](docs/GLOSSARY.md) 加一行，写出 Laravel 里的对应名。
- 改名写进 CHANGELOG 的 Unreleased 破坏性变化：同一 Unreleased 里新增条目引用的旧名字一并改写成新名字，`docs-check` 把 CHANGELOG 当历史文件不核对旧名字。
- 能力明确不做：在 SPEC 第 1.1 节能力边界表或该 plugin 的 README 写一行结论与替代写法。
- 教程一篇接近 400 行：按主题拆出新的编号篇，同步 `docs/guide/README.md` 的分篇列表、英文版与指向旧锚点的链接，不靠压缩段落腾行数。
- 新增 docs-check 规则：接入 `tools/xtask/src/docs_check/steps.rs` 的运行顺序表，再在同目录 `registry.rs`、下面的规则表与 `docs/README.md` 的定位表各登记一次。
- 新增或改名类型、方法、配置键、环境变量、feature、错误码、指标、告警、命令或文件：先查 [命名规范](docs/NAMING.md) 的对应一节与例外表再取名。能机械判定的规则在 `code-shape`（`tools/xtask/src/code_shape/naming/`）、`manifest-check`（`tools/xtask/src/manifest_check/naming.rs`）与 `docs-check`（下表「命名」行与 `guide_pages.rs`、`alerts.rs`）里，各条出处写在 NAMING.md 第 12 节；规则误判时收窄规则，确属例外的名字只登记在 `tools/xtask/src/code_shape/naming/exceptions.rs`，并在 NAMING.md 例外表写理由。
- 有了新的性能实测：先写以 revision 命名的验收记录，再把 [当前性能结果](docs/PERFORMANCE.md) 里对应行的数字、revision 与记录链接换成新值；性能数字只出现在那一页，BENCH、README、教程与设计文档写场景名并链接过去。
- 应用从旧 rev 升级：在本仓库的克隆里运行 `cargo xtask upgrading --since <应用固定的 rev>`，按文件顺序列出引入提交不全在该 rev 里的 UPGRADING 小节（含还写着 `Unreleased` 的），主题表里标为「已并入 X」的小节缩进列在 X 之下，X 不需要处理时单独列出并注明并入了哪一节；只读，不改文件。

`cargo xtask docs-check` 把下列文档约定变成门禁，改文档后在本机运行。它扫描 git 跟踪的 Markdown，含 `.stdai/standards/`；`third_party/` 下各副本目录、`.stdai/help/` 与生成物 `.claude/`、`.codex/`、`.agents/` 跳过，`third_party/README.md` 照常检查。入口是 `tools/xtask/src/docs_check/mod.rs`，「规则模块」列是同目录下实现该约定的文件，同名加 `_tests` 的文件或 `tests/` 目录是它的用例；失败信息以 `FAIL: <文件>:<行>:` 开头，按模块名找规则：

| 约定 | 规则模块 | 判定 |
|---|---|---|
| 链接与布局 | `links.rs`、`slug.rs`、`layout.rs` | 相对链接与标题锚点能解析；`docs/LAYOUT.md` 的目录树与 git 跟踪的文件一致 |
| 节号引用 | `section_refs.rs` | `CHANGELOG.md`、`docs/UPGRADING.md` 与 `docs/verification/` 以外的 Markdown 里，指向 `.md` 文件、不带 `#` 锚点的链接之后紧跟「第 N 节」或英文版的 `section N` 时失败；节号写进链接文字，链接带目标标题的锚点，章节重排后由链接检查报出过期的锚点；链接之外，紧跟在文档名（`.md` 路径或 SPEC、BENCH 这类全大写简称，依次按 `docs/`、所在目录与仓库根解析）之后的「第 N 节」或 `section N`，目标文档没有以这个节号开头的标题时失败，`.stdai/standards/` 的源渲染到深度不同的目录，写不出通用的相对链接，靠这一条核对 |
| 代码路径 | `code_paths.rs` | 行内代码里带 `/` 与扩展名的路径要真实存在，按包目录、文档目录、仓库根依次解析；读者工程的路径不检查：包外文档里以 `src/`、`config/` 开头的路径，以及 `code_paths.rs` 的 `READER_ROOTS` 白名单里的目录开头的路径（模板名 `errors/4xx.html`），文档新写读者工程的其他目录时先登记进白名单。路径后写了 `:行号` 时，行号不能超过该文件的行数，也不能落在空行上；行号随源码改动漂移，登记长期有效的位置时写路径加函数或类型名 |
| 补丁与 feature | `patches.rs`、`patch_markers.rs`、`features.rs` | 根 README 的补丁表覆盖根 `[patch.crates-io]`（根 manifest 没有补丁表时不检查）；`third_party/README.md`「引用编译期标记的 crate」列出的 crate 与生产代码里引用 `REQUIRES_KXED_PATCH_CRATES_IO_IN_ROOT_CARGO_TOML` 的 crate 一致；文档引用的 feature 名真实存在 |
| 补丁退场 | `patch_retirement.rs` | 根 `Cargo.toml` 删掉最后一个 crates.io 补丁项后，仍含该模块 `PATCH_TERMS` 所列写法的行失败；生产代码不再引用编译期标记后，仍出现标记名的行失败；本行不含这些写法，退场后照样成立；`CHANGELOG.md`、`docs/UPGRADING.md` 与 `docs/verification/` 是历史记录，不扫描。删除流程见 [`third_party/README.md`](third_party/README.md) |
| 指标与错误码 | `metrics.rs`、`codes.rs`、`sources.rs` | 文档里的 `kxed_*` 指标由生产代码产生，带标签的 family 列在 DESIGN 第 18.2 节，总表写出的标签名与生产代码里该 family 的字面格式串一致（只核对字面 family 名后紧跟字面标签的写法，family 名或标签名是插值的格式串不核对，所以生产代码的标签格式串写字面 family 名；histogram 的 `le` 不计）；生产代码里实现了返回 `&'static str` 的 `code()` 或以字面量调用 `with_code` 的文件自动算作错误码来源，其中的每个 code 在 SPEC、RESIDENT、LIVECELL、FLY 或 Session README 有定义；这些文档里以 `task_`、`resident_` 或 `fly_` 开头的行内代码必须是生产代码里仍存在的 code 或标识符，改名或删除后留下的旧码会被拦住 |
| 告警与工具 | `alerts.rs`、`tools.rs` | `deploy/observability/README.md` 的告警数与规则文件一致；下文「前置工具」表与 `cargo xtask doctor` 检查的工具一致 |
| Rust 示例 | `snippets.rs` | `docs/` 下的直接子 Markdown（`FLY-GUIDE.md`、`UPGRADING.md` 除外，`docs/guide/` 分篇不是直接子文件）与 `crates/`、`capabilities/`、`plugins/` 下和 `Cargo.toml` 同级的 Markdown，含会编译的 `rust` 代码块的文档要被该 crate 的 `src/lib.rs` 以 `#[cfg(doctest)] #[doc = include_str!(..)]`（或 `#[cfg_attr(feature = "..", doc = include_str!(..))]`）引入，由 gate 的 `doctest` 步编译运行；`docs/guide/` 分篇与 `FLY-GUIDE.md` 由 guide-check 重建，`UPGRADING.md` 的改前块是已删除的 API 不编译；不能单独编译的块写 `rust,ignore`，紧挨 fence 的上一行写 `<!-- 不编译：理由 -->`；没有语言的 fence 与 rustdoc 不认识的属性判为失败 |
| 摘录与源文件 | `excerpts.rs` | `CHANGELOG.md`、`docs/UPGRADING.md` 与 `docs/verification/` 以外的 Markdown 里，紧挨 fence 的上一行写 `<!-- 不编译：摘自 <path>，.. -->` 的代码块，路径先按文档所在目录解析、再按仓库根，必须是受版本管理的文件；块里每一行非空、非整行注释的代码去掉空白后是该文件去掉空白后的子串，rustfmt 折行不影响判定。只示意写法、与示例不逐行相同的块不写「摘自」 |
| 发布顺序 | `releasing.rs` | `docs/RELEASING.md` 的补传顺序表按各 crate 的 workspace 依赖（normal、optional、dev、build，含 target 段）重算，每个可发布 crate 排在它全部依赖所在行的下一行，表里缺项、多项或行号不符都失败；「没有 `publish = false` 的 N 个 crate」一句的 N 必须等于 `crates/`、`capabilities/`、`plugins/` 下没有 `publish = false` 的 manifest 数，缺这句也失败 |
| 报错原文 | `diagnostics.rs` | `docs/verification/` 以外的 Markdown 在「首行是」「报」之后用行内代码引用的报错文本，必须能由 `tests/ui` 下 `.stderr` 快照或 Rust 源码的某一行产生：源码里的 `\"` 按 `"` 比对，`{..}` 格式参数可对应任意具体值但引文至少一半字符要逐字对上，`<path>` 这类尖括号占位符与 `...` 把引文切成几段分别核对；外部工具的输出与由多个参数拼成的报错不用这两个引导词 |
| 副本许可证 | `licenses.rs` | `third_party/` 下每个副本、每个 `*/assets/vendor/` 目录至少有一个超过 200 字节的 `LICENSE*` 文件；vendor 目录放每个上游项目的许可证正文，同目录 README 登记许可证与版权人 |
| 示例 curl | `curl.rs` | full-backend 示例里请求受保护路径的 curl 带 `authorization` 头 |
| 英文版 | `translations.rs` | `docs/en/` 的 README、MODEL 与 `docs/en/guide/` 下每篇和中文版的同名文件成对，`docs/guide/` 与 `docs/en/guide/` 任一侧多出的文件都失败；成对的文档标题层级与编号相同，代码块去掉整行注释后逐字节一致；改中文版的代码时同步英文版 |
| CHANGELOG 与升级指南 | `changelog.rs`、`upgrading.rs`、`upgrading_history.rs`、`upgrading_trace.rs` | 「破坏性变化」的每一条链接到 `docs/UPGRADING.md` 的对应小节；其他分节的顶层条目写出 `changelog.rs` 的 `MIGRATION` 所列要应用改代码的措辞（「要自己」「的代码改」「需手工」等）时同样要链接，否则移到「破坏性变化」；每个顶层条目连同子项按段落的数法不超过 600 字，只写结论与链接；条目中间出现「，- 」这类列表标记，或与同一分节的另一条相同、整条出现在另一条里时失败，这是 rebase 拼接的残片；UPGRADING 每个二级小节的第一段以「引入提交：」开头，列出 `` `<8 位短哈希>`（YYYY-MM-DD） ``，多项用「、」分隔；还没有回填哈希的提交写 `Unreleased`，只有 `CHANGELOG.md` 的 `## [Unreleased]` 下「破坏性变化」条目链接到的小节可以这样写，其他小节写 `Unreleased` 判为失败；`a15f458b` 之后改过 UPGRADING 的提交按 `git log -p` 逐个退回比对，同一提交改了 `docs/` 与 `CHANGELOG.md` 以外文件、又让某个小节表格行变多的提交必须列在该小节的引入提交行里（改名的小节按目录位置接上旧标题），比已列出的最新加行提交更新的那些可以共用一个 `Unreleased`；每个二级小节都要以 `](#小节)` 链接登记在第一个小节之前的主题表里 |
| 提交哈希 | `commits.rs` | `docs/verification/` 以外的 Markdown（含 `.stdai/standards/`）里反引号包住的 7 到 12 位、同时含数字与字母的小写十六进制串必须是 HEAD 可达的提交；rebase 后的分支哈希改写成 main 上同一 subject 的提交；40 位全长哈希视为外部仓库版本，不检查 |
| 集群一致键 | `cluster_keys.rs` | `docs/CONFIGURATION.md`「集群一致键」表第一列的键与生产代码 `config_section!(.., cluster_consistent = [..])` 登记的键（加同文件 `const NAMESPACE` 前缀）及 `#[derive(ConfigSection)]` 上 `#[config(cluster_consistent = [..])]` 登记的键（加 `#[config(namespace)]`，缺省按类型名派生的前缀）逐项相同；其他表格写「集群内必须一致」或「集群内各进程必须一致」的键必须已登记 |
| 配置键引用 | `config_keys.rs` | `CHANGELOG.md`、`docs/UPGRADING.md` 与 `docs/verification/` 以外的 Markdown 用行内代码写的 `a.b.c`，第一段是键表里出现过的根时，必须是已登记的键：`docs/CONFIGURATION.md` 与 `crates/`、`capabilities/`、`plugins/` 下 Markdown 里表头首格含 `key` 或「键」的表格，第一列列出的键，或生产代码 `const NAMESPACE` 的取值。引用可以是已登记键的段前缀（`tasks.storage`），`<name>` 占位匹配任意一段，`*` 结尾按前缀匹配，`[..]` 下标忽略；末段是文件扩展名的不算键。与键同形的 API 名或 wire 消息名登记在该模块的 `NOT_CONFIG_KEYS` |
| 键表缺省值 | `config_defaults.rs` | `CHANGELOG.md`、`docs/UPGRADING.md` 与 `docs/verification/` 以外的 Markdown 里，表头首格含 `key` 或「键」、另有一列表头含 `default`、「默认」或「缺省」的表格，第一格恰好是一个行内代码键、缺省值格以行内代码开头且其后紧跟单元格结尾或 `，`、`；`、`。`、`（` 的行，记为该键的缺省值（两端的 `"` 去掉，`[..]` 下标忽略）；同一个键在两处以上记出的缺省值必须相同，失败信息列出全部位置。缺省值格以散文开头（「空」「必填」「见 README」）的行不参与比较。生产 `.rs` 里恰好有一个 `const NAMESPACE: &'static str = "<ns>"` 的文件，`fn defaults()` 体内第一个 `json!({ .. })` 的字符串、数字、`true`、`false` 与 `null` 字面量按 `<ns>.<嵌套键>` 记为代码缺省值（数字去掉 `_`），文档记出的同一个键必须与它相同；常量、函数调用与数组不比对 |
| non_exhaustive 清单 | `non_exhaustive.rs`、`config_fields.rs` | `docs/DESIGN.md` 以「公开错误类型统一是 `#[non_exhaustive]`」开头的一行与紧随其后的列表，列出的类型与生产代码里带 `#[non_exhaustive]` 的 `pub enum` 和名字以 `Error` 或 `Err` 结尾的 `pub struct` 逐项相同；列表之后的下一段与它的列表列为不加属性的类型，不能带这个属性，名字以 `Error` 或 `Err` 结尾、没带属性的 `pub enum` 与 `pub struct` 必须列在这一段；带属性但不是错误的公开枚举登记在该模块的 `EXEMPT`，豁免的名字必须真实存在且不在清单里；生产代码里字段全部公开的 `pub struct *Config`（brace 与 tuple struct，含泛型与 where 子句）必须带属性，刻意不加的按文件路径、类型名与非空理由登记在 `CONFIG_EXEMPT`，登记的文件里必须真有这样一个不带属性的类型 |
| 枚举复述 | `enum_tables.rs` | `docs/SPEC.md` 表头为 `错误 \| 变体 \| HTTP 状态 \| code` 的表里，每个错误类型各行变体列合起来（第一个全角冒号之后的说明与全角括号里的限定语不算）与生产代码里同名 `pub enum` 的变体逐个相同；`docs/DESIGN.md` 插件表 `SessionPlugin` 行在「`session.backend` 的」之后用「、」连接的取值与 `SessionBackendKind` 变体的 snake_case 形式逐个相同；`docs/GLOSSARY.md` 在「`TableDensity` 是表格行高的」之后用「、」连接的档名，以及 `docs/SDUI.md` 表头前两列为 `TableDensity` 与 `data-density` 的表里各行首列的档名与第二列的取值，与 `TableDensity` 的变体及其小写形式逐个相同 |
| prelude 表 | `prelude.rs` | `docs/SPEC.md` 以「prelude 只放」开头的段落后的表与 `crates/kxed/src/prelude.rs` 的导出逐名相同：`kxed_macros` 的导出在「宏」行，`as _` 的导出在「匿名引入的 trait」行，带 `#[cfg(feature ..)]` 的匿名导出在该行「打开 … feature 时另有」之后，其余导出的末段名在「类型」或「其他」行，与宏同名的 serde trait 随宏列出；全角括号里的说明不算列出的名字，缺少或多出都失败 |
| 根路径表与模块表 | `spec_modules.rs` | `docs/SPEC.md`「公开名字与 prelude」一节首列为「类别」的根路径表与首列为「模块」的模块表，与 `crates/kxed/src/lib.rs` 的公开导出逐名核对：根路径上 `pub use` 与 `pub mod` 的名字（`prelude` 除外）要在两张表的某个行内代码里出现；每个内联 `pub mod` 都要有标签格为 `kxed::<模块>` 的行，这一行其余单元格的行内代码要列出该模块（含嵌套子模块）`pub use` 的每个名字，带路径的写法取末段，`#[doc(hidden)]` 的项不算；`crates/kxed/src/plugins/mod.rs` 以文件声明的每个 `pub mod <name>;` 读入 `plugins/<name>.rs` 后同样要有标签格为 `kxed::plugins::<name>` 的行，按同一规则列出全部再导出，这些行里的名字不算根路径名字；整体再导出外部 crate 的 `kxed::tokio` 只在「其他」行写模块名；标签指向两个文件都不导出的模块也失败 |
| 新增名字的出处 | `changelog_names.rs` | `CHANGELOG.md` 每个「### 新增」节里，行内代码以 `App::<方法>` 开头的，`docs/GLOSSARY.md` 表格首列的术语、两份文档的行内代码或 SPEC 第 3 节 `App` 方法表的首列要写到这个方法；行内代码整体是 facade（`lib.rs` 与 `plugins/`）导出的类型或 trait 名（可带 `<..>` 或 `(..)`）的，同样要在术语表首列或两份文档的行内代码里出现；常量与外部类型不检查 |
| 公开名字的术语 | `glossary_coverage.rs` | `crates/kxed/src/prelude.rs`、`crates/kxed/src/lib.rs`、`crates/kxed/src/plugins/mod.rs`、`crates/core/src/lib.rs` 与 `plugins/`、`capabilities/` 下带 `Cargo.toml` 的 crate 的 `src/lib.rs` 里，顶层与内联 `pub mod` 块中 `pub use` 导出的类型与 trait 名（首字母大写且不全是大写，别名取别名，`as _` 取原名）必须作为整词出现在 `docs/GLOSSARY.md` 里，不设豁免表；前四个根文件里以文件声明的公开模块（`pub mod x;`，如 `kxed::plugin`、`kxed::logging`、`kxed::plugins::cache`、kxed-core 的 `plugin`）对应的源文件按同一规则核对；`#[doc(hidden)]` 的导出与模块、glob、`__` 开头的名字与模块，以及路径开头不是 `crate`、`self`、`super`、`kxed*` 或本文件子模块的外部 crate 再导出不算 kxed 的公开名字；`kxed-fabric` 属于框架内部，不查 |
| 进程内数据面 | `process_local.rs` | `docs/SCALING.md`「进程内数据的判定」表第一列与 `crates/core/src/topology.rs` 中 `ProcessLocalSurface::name` 的取值逐项相同 |
| 发布包 fixture | `fixtures.rs` | `tests/repo/README.md` 列出的 fixture consumer 链接与 `tests/repo/fixtures/` 下的子目录双向一致：README 漏列或多列一个 consumer 都失败 |
| 官方 plugin 索引 | `plugin_index.rs` | `plugins/README.md`「Integration Plugin」与「Livecell 分层」两节表格行里 `](<目录>/README.md)` 链接的目录，与 `plugins/` 下带 `Cargo.toml` 的 package 目录双向一致：新增 package 没登记、或链接指向已不是 package 的目录都失败 |
| 轮次命令副本 | `round_commands.rs` | 同上范围的 Markdown 里抄写的 `task-sql` 基础筛选、`task-sql` 的 nextest 命令前缀与 `task-kv` 的 docker、cargo 命令，必须包含 `tools/xtask/src/services/commands.rs` 的 `documented()` 给出的完整片段；表格单元格里转义的竖线按普通竖线比对。改轮次命令只改 `commands.rs`，再按失败信息同步副本 |
| 已删除 API 名 | `removed_names.rs` | `CHANGELOG.md`、`docs/UPGRADING.md` 与 `docs/verification/` 以外的 Markdown，`.sh`、`.ts`、`.mjs`、`.json`、`.toml`、`.yaml`、`.yml` 文件全文（不含 `third_party/`、`assets/`、`vendor/` 与 `*-lock.*`），`docs/UPGRADING.md` 里上一个非空行以「改后」开头的代码块，以及生产 `.rs` 文件的注释与字符串字面量（不含 `third_party/`、`tools/xtask/`、`fuzz/`、`tests/` 目录、`tests.rs`、`*_tests.rs` 与内联的 `#[cfg(test)] mod`）不得出现 `tools/xtask/src/docs_check/renames/` 的 `REMOVED`、`RENAMES` 与 `INTERNAL` 名单里的名字；名单也收录告警描述里指向已删除概念的旧说法，名字两端是标识符字符时按整词匹配，与现存 API 同名的旧方法按 `Type::method` 限定路径登记，失败信息写出现行写法；任一条的现行写法原样或去掉 `Type::` 前缀后又是某条的旧名时失败，再改名时旧条目的现行写法同一提交回填成最终名字；全部名字建成一个 aho-corasick 自动机，每行只扫一遍 |
| Rust 代码里的旧名 | `code_identifiers.rs` | `third_party/` 与 `tools/xtask/src/docs_check/` 以外的 `.rs` 文件（`tests/` 目录、`tests.rs` 与 `*_tests.rs` 也算）去掉注释、字符串与字符字面量后，不得按整词出现 `INTERNAL` 与 `RENAMES` 公开表里标识符形态的旧名（长度不少于 6，是含下划线的 snake_case 或至少两段的 CamelCase），也不得出现公开表里每段都是标识符的 `Type::method` 旧路径；`code_identifiers.rs` 的 `SAME_SPELLING` 只列与现行内部标识符同拼写、含义无关的公开旧名（配置键、错误码、span 名）。`INTERNAL` 登记内部字段、函数、测试辅助与注释措辞的改名，以及要按裸方法名拦下 `.method()` 调用的公开 getter；测试文件（同上三类）与生产源码内联 `#[cfg(test)] mod` 的注释与字符串不得出现名单里的任何名字与措辞，同一个名字在文档与生产源码其余部分的注释、字符串里的出现由上一行的规则检查 |
| 升级指南现行链接 | `upgrading_links.rs` | `docs/UPGRADING.md` 小节的散文或表格（代码块以外）出现名单里的名字时，该小节要么是 `tools/xtask/src/docs_check/renames/sections.rs` 的 `CURRENT_SECTIONS` 或 `RENAMES` 为这个名字登记的现行小节，要么带指向它的 `](#小节)` 链接；表头末列是「迁移」的表格，这一列照抄的是写法，只有现行小节可以在这一列写旧名，链接不算；名单里每个名字都要登记现行小节，登记的小节必须存在 |
| 升级指南重复行 | `upgrading_duplicates.rs` | `docs/UPGRADING.md` 同一个二级小节里表头末列是「迁移」的表格，两行的倒数第二列写到 `REMOVED` 或 `RENAMES` 里同一个名字、「迁移」列又逐字相同时失败，这是后一轮重复追加的同一条迁移；同一个旧名在不同表面上的改动（Rust 字段与 `/stat` 键）迁移写法不同，各占一行 |
| 散文重复 | `repetition.rs` | 任意两个散文段落（同一文件或不同文件）有 50 个以上相同的连续字符即失败，每对段落只报一次；比较前只保留字母、数字与汉字，链接只留文字；代码块、表格、标题、HTML 与行内代码不算。`CHANGELOG.md`、`docs/UPGRADING.md`、`docs/verification/`、`docs/en/` 与 stdagent 生成的根 `CLAUDE.md`、`AGENTS.md` 不扫描，`.stdai/standards/` 照常扫描。命中时把细节留在主参考，另一处改成链接；确属多处共用的细节登记进细节归属表，不设豁免清单 |
| 细节归属 | `ownership.rs` | `docs/README.md` 里表头为 `细节 \| 识别文本 \| 主参考` 的表必须存在；每个识别文本仍出现在自己的主参考里，主参考的锚点能解析，否则判为登记过期；扫描范围同上，主参考之外的散文与表格单元格出现识别文本即失败，代码块内不算 |
| 段落上限 | `paragraph_length.rs` | `docs/` 下的直接子 Markdown（`UPGRADING.md` 除外）、根 `README.md`、`SECURITY.md`、`CONTRIBUTING.md`、`docs/en/README.md`、`docs/en/MODEL.md`、`third_party/README.md`、`capabilities/` 与 `plugins/` 下的全部 Markdown（README 与 `STORAGE.md`、`REDIS.md`、`SYNC.md` 这类合同），以及 `deploy/`、`examples/`、`crates/`、`fuzz/` 下每一层的 `README.md` 里，每个段落与每个列表项不超过 600 字，每个表格单元的散文不超过 350 字；只数字母、数字与汉字，段落与列表项里的行内代码计入，表格单元里的行内代码、链接地址、标题与代码块不计。超出时拆成列表项、表格或几个段落，每段只讲一件事；单元超出时把说明移到表后。`docs/GLOSSARY.md` 另按行限制：每个表格行的源码字符数（含标点、行内代码与链接地址）不超过 600，名字清单类条目按域拆成多行 |
| 教程分篇 | `guide_pages.rs` | `docs/guide/` 下的分篇命名为 `NN-<小写主题>.md`，编号从 01 连续；`docs/guide/README.md` 按顺序链接全部分篇与 `troubleshooting.md`；中英文索引编号列表里的链接文字等于该篇 H1 或 H1 冒号前的部分，`troubleshooting.md` 写在编号列表之外；每篇 H1 之后的首段不超过 2 句、120 字，其他散文段不超过 300 字；第一个代码块在第二个 `##` 标题之前，语言是 `toml` 或 `rust`；恰好一个 `## 验证`，其中至少一个 `bash exec` 块；单篇不超过 400 行 |
| 运维命令名 | `command_names.rs`、`command_reserved.rs` | 命令清单从代码静态提取，不运行应用 binary：`crates/`（`crates/smoke` 除外）、`capabilities/`、`plugins/` 生产代码里 `#[command(name = "..")]` 的路径与 `destructive` 标记，`crates/kxed/src/app/cli/` 里内建命令的 `path: &[..]`，以及常量 `RESERVED_ROOTS`（`serve`、`help`）与 `CONFIG_CHECK`。`CHANGELOG.md`、`docs/UPGRADING.md` 与 `docs/verification/` 以外的 Markdown 里，行内代码与 `bash`、`sh`、`console` 代码块中 `./app ` 或 `cargo run -- ` 之后连续的小写 kebab-case 词必须以一条命令开头（其后的词是位置参数），或整体是某条命令的前缀（命令组）；`examples/` 声明的命令与文档自己 `rust` 代码块里声明的命令也算存在，后面直接是选项或 `<占位符>` 的调用不检查。`docs/guide/09-commands.md` 与英文版里表头首格是「命令」或 `Command` 的表，第一列的行内代码合起来与编进 binary 的命令逐条相同，多写、漏写、写错都失败。`docs/SPEC.md`「破坏性命令（..）」括号里的行内代码与带 `destructive` 标记的命令逐条相同 |
| 故障矩阵 | `fault_matrix.rs` | `docs/FAULT-MATRIX.md` 每张证据表里，表头不以「能力」「故障」「放置」开头的列是证据格（表头含「做法」的表不算证据表）。证据格只能是三种写法：以 PASS 为链接文字、链到 `docs/verification/` 下一份存在的记录，并在同一格用行内短哈希写出实际运行的 revision；以 UNKNOWN 为链接文字、链到 `docs/KNOWN-ISSUES.md` 的行锚点；或「不适用」。首列与 PASS 格点名的用例文件（已跟踪路径或用例名）在该 revision 之后有提交改动时 PASS 格失败。行锚点是 KNOWN-ISSUES 表格单元开头的 `<a id="..."></a>`，节标题锚点不算 |
| 验收记录的 UNKNOWN 登记 | `verification_unknowns.rs` | `docs/verification/` 下日期不早于 2026-10-13 的记录（更早的豁免），节名含「未运行」的表格要有「状态」列。任何表格里，有单元以 `UNKNOWN` 开头、含 `LEAK` 或「来源未定」的行要链到 `docs/KNOWN-ISSUES.md` 的行锚点；有单元以 `PASS` 开头、没有 `FAIL -> PASS`，而某一句散文（以句号或分号断句，「」里的引文不算）写了未被否定的「超出」「超限」「只差」「超过」「高于」或「大于」，并带「预算」或「上限」与数字的行同样要链到行锚点；表格外写了 `PASS` 的段落与列表项同样判定，在同段链到行锚点。单元散文里任意位置的 `FAIL` 词元（行内代码与 `FAIL 0` 计数除外）：后面不是 `-> PASS` 的，所在行链到行锚点或修好它的后续记录；是 `FAIL -> PASS` 的，同一单元在反引号里写出修复提交的短哈希，或链到后续记录、行锚点，状态列以 `FAIL` 开头时这些证据可写在同一行的其他单元，只写归因的不放行。之后补跑通过的项写成 `UNKNOWN -> PASS`，并链到补跑的那份记录；作为证据链到的其他记录，文件名里的日期不能早于本记录；补跑写在同一记录后文时链到标题含「复跑」或「补跑」的节，链到其他节时 `UNKNOWN -> PASS` 那一格要在反引号里写出补跑的提交 |
| 已知问题行锚点 | `known_issues.rs` | `docs/KNOWN-ISSUES.md` 的每个表格行都要有 `<a id="..."></a>` 行锚点，同一个 id 不能出现在两行，也不能与标题锚点重名；故障矩阵与验收记录只认行锚点。验收记录与 CHANGELOG 之外的 Markdown 里，写了 `UNKNOWN` 的段落、列表项或表格格链到 `docs/KNOWN-ISSUES.md` 时也只能链行锚点 |
| 表格列数 | `table_columns.rs` | 全部 Markdown 表格（代码块里的除外）每一行的单元格数等于表头列数，行内代码与 `\|` 里的竖线不算分隔；GFM 渲染时丢掉多出的单元格，两行粘成一行时后一行整行消失 |
| 文档索引 | `doc_index.rs` | `docs/` 下每个直接子 Markdown（`README.md` 本身除外）都被 `docs/README.md` 以同目录相对链接引用至少一次 |
| 验收记录索引 | `verification_index.rs`、`verification_counts.rs` | `docs/verification/` 下每份记录（`README.md` 本身除外）都被 `docs/verification/README.md` 以同目录相对链接引用至少一次；索引末列「结果计数」只写 PASS、FAIL、UNKNOWN 的个数（按记录各表第二列的状态数出，行文字不超过 400 字符）；verify-all 运行一节只列含 gate 或 release 阶段的记录，readme-consumer 记录列在标题含 readme-consumer 的小节；`docs/FAULT-MATRIX.md` 里任何链到 `verification/` 的链接，指向的记录都存在；格子链到的记录之后，没有更新的记录给出首列行内代码点名的步骤（带连字符的小写词，如 `fly-cluster`）的 PASS（首列含该步骤、不含 `LEAK`、第二列以 PASS 开头的表格行），新旧按文件名日期，同一天按索引里的先后（各节新的在上）。末列表头是「证据」的表改链最新记录；按后端分列的格子也可以在同一格用反引号写出所链运行的 revision，并链到 `docs/KNOWN-ISSUES.md` 里说明这个后端为何没有重跑的一行 |
| 验收记录的身份与结论 | `verification_claims.rs` | 记录里首格为「收口身份」的行（没有时为「代码身份」与「代码」行，前者由 verify-all 生成）、索引「代码身份」列给出的身份，以及 HEAD 历史里提交标题写的提交哈希，都必须是 HEAD 可达的提交。格子里取 `收口身份` 后紧跟的哈希，其次 `代码身份`，都没写时取第一个提交哈希，短哈希与 40 位全长哈希都算。rebase 前的本地提交不可达，身份写 main 上树相同的提交，没有时写它在 main 上最近的祖先，本地提交只用文字描述，并写出两者相差的文件。2026-10-13 起的记录里，以 `PASS` 开头的格子不能含没接 `-> PASS` 的 `FAIL` 词元，首跑失败、复跑通过写成 `FAIL -> PASS`；收口提交的标题照同一写法，这一条是约定，不做机械核对。已推送到 main、标题无法改写的提交登记在 `verification_claims.rs` 的 `PUSHED_SUBJECTS`，只收已推送的提交，未推送的标题直接改写 |
| 命名 | `naming_exceptions.rs`、`doc_names.rs`、`env_names.rs`、`config_names.rs`、`code_names.rs`、`metric_names.rs`、`command_verbs.rs` | `tools/xtask/src/code_shape/naming/exceptions.rs` 的每个例外名字都写在 `docs/NAMING.md` 例外表第一列；`.github/`、`.stdai/`、教程与验收记录以外的 Markdown 叫 `README.md`、`CHANGELOG.md` 或 `UPPER-KEBAB.md`，2026-10-13 起的验收记录叫 `<YYYY-MM-DD>-<8 位小写十六进制>-<kind>.md`，脚本是小写 kebab 加 `.sh`；`deploy/` 下 YAML 的 `KXED__X: ${..}` 不用只差下划线的宿主变量，生产代码以字面量读取或定义的单下划线 `KXED_*` 只有加载器选择器、进程引导变量、`KXED_TEST_*` 与 NAMING 例外表里的宿主专属项（`LiveBrowser` 读的 `KXED_BROWSER_CHROME`）；键表里的配置键不带单位后缀、`_deadline`、`_tick`、`inflight` 与否定式开关，旧值键以 `previous_` 开头，`<x>_id` 不与子表 `<x>` 并存；错误码带 `docs/NAMING.md` 第 6 节的域词或在白名单里、以情形词结尾，NAMING 的词表各行与 `code_names.rs` 的常量逐词相同（`app_error` 与上游 `_server_error` 除外）；生产代码产生的 `kxed_*` 指标不写 `inflight`、复数结局后缀与 `_in_flight`、`_limit` 前的复数主语，非 `_total` 的指标不以 `active`、`open`、`required` 或 `ed`、`ing` 结尾的词收尾（`metric_names.rs` 的 `SWITCHES` 登记的 1/0 gauge 除外），上限不写 `_max_<名词>`（`_max_seconds`、`_max_bytes` 这类观测最大值除外）；命令末段是动作表里的动词，单段只给内建命令，删除、清空、撤销与重置类命令带 `destructive` |
| 规则表 | `rule_tables.rs` | 本表的「规则模块」列、`docs/README.md` 规则定位表的「源文件」列与 `registry.rs` 的 `RULES` 清单，各自列出的文件名合起来必须等于 `tools/xtask/src/docs_check/` 下的规则模块，缺一个或多一个都失败；`mod.rs`、`tests.rs`、以 `_tests.rs` 结尾的用例与下一段的共用工具不算规则模块 |

`markdown.rs`（标题、代码块、行内代码与表格的解析）、`tracked.rs`（git 跟踪的文件集合与相对路径规范化）、`registry.rs`（`docs-check` 通过时打印的规则清单，每条注明判定与规则模块）、`steps.rs`（规则的运行顺序表）、`documents.rs`（逐篇 Markdown 只读一次再交给各规则）与 `rust_text.rs`（Rust 源码拆成注释与字符串、代码两份）是共用部分，不对应单独的约定。新增规则时在 `mod.rs` 声明模块，在 `steps.rs` 的 `STEPS` 或 `documents.rs` 的逐篇循环里接入，在 `registry.rs` 加一条、在本表与 `docs/README.md` 定位表各登记一次，后三处漏掉任何一处 `rule_tables.rs` 都会失败。

散文重复的阈值取 50 个字符，按去掉空白与标点后的字母、数字和汉字计数。50 个字符大约是一句完整的中文规则句，照抄一句规则就会命中。行内代码不计入：键名、指标名与状态枚举是对名字的引用，一串 plugin 名或指标名去掉标点就超过 50 个字符，计入时多处正常引用也会命中。阈值再低会把短引导语也判成重复，再高则放过整句照抄。改阈值只改 `repetition.rs` 的 `THRESHOLD`，并在这里写明新的依据。

段落上限取 600 字，是教程 300 字上限的两倍：合同要把一条规则的条件、例外与错误码写全，比教程的段落长，但一段超过 600 字时里面通常有三条以上互相独立的规则，读者找不到要的那一条，别的文档也只能链接到整段。口径与取值的依据：

- 行内代码计入。合同文本大半是键名、类型名与命令，不计时一段 1200 个字符的文字也在上限之内。
- 表格单元只数散文，上限 350 字。单元里成串的指标名与类型名由各自的规则逐名核对，拆不开；单元只能写成一行，散文超过 350 字时把说明移到表后的段落或列表。
- 各目录的 README 在使用者的走读路径上，与合同同一上限。`capabilities/` 与 `plugins/` 下 README 以外的 Markdown 是存储协议与同步合同，同样在范围内；`tests/`、`benchmark/` 与 `tools/` 不在范围内。

改上限只改 `paragraph_length.rs` 的 `LIMIT` 与 `CELL_LIMIT`。

`command_reserved.rs` 核对命令保留名：`crates/macros/src/expand/command/rules.rs` 的 `RESERVED_ROOTS`、`RESERVED_SHORTS`、`GLOBAL_OPTIONS` 与 `FORCE_OPTION` 必须与 `crates/core/src/command/registration.rs` 逐项相同；facade 的 `dispatch.rs` 与 `tree.rs` 不写 `serve`、`help` 字面量，`tree.rs` 的 `SERVE` 常量值必须在 `RESERVED_ROOTS` 里。

`upgrading_history.rs` 按目录位置给改名的小节接上旧标题；旧标题消失而新标题个数不同、改名配不上时，`upgrading_trace.rs` 点名小节标题与提交并判失败，不跳过这个小节的追溯。

破坏性变化写进 CHANGELOG 的 Unreleased 时，同一提交在 [升级指南](docs/UPGRADING.md) 补齐对应小节：引入提交行、改前改后的写法与定位旧写法的 `rg` 搜索式，CHANGELOG 只留一行加链接。同一主题的多条变化合并成一条，引入提交行追加本次提交；仓库不打 tag，固定在旧 rev 的应用靠这一行判断哪些小节适用。改动所在的提交生成之前写不出它的哈希，先在引入提交行写 `Unreleased` 与改动一起提交。`docs-check` 放行 CHANGELOG `[Unreleased]` 的破坏性变化条目链接到的小节里的 `Unreleased`，所以一轮里先后提交的多个改动各自检出都能通过；一轮的收尾提交（写入验证记录的那个）把本轮的 `Unreleased` 统一换成各自引入提交的哈希。`docs-check` 不核对 `Unreleased` 是否已回填，但回填成哈希之后，漏列给小节加了表格行的提交会 FAIL；收尾提交前用 `rg -n '^引入提交：.*Unreleased' docs/UPGRADING.md` 确认没有输出。

删除或改名公开 API、配置键、错误码或指标时，同一提交把旧名字与现行写法登记进 `tools/xtask/src/docs_check/renames/removed.rs` 的 `REMOVED`，并在同目录 `sections.rs` 的 `CURRENT_SECTIONS` 登记给出现行写法的小节；改名也可以把旧名、现行写法与现行小节写成一行，按域登记进同目录的 `RENAMES`：kxed-core、facade、Fabric 与 Event 是 `framework.rs`，Task 与 Resident 是 `task.rs`，官方 plugin 是 `plugins.rs`，认证与账户是 `auth.rs`，Livecell、SDUI 与 Fly 是 `livecell.rs`，基准与宿主变量是 `variables.rs`，返回 bool 的函数补 `is_` 等谓词前缀是 `predicates.rs`，配置键与限额字段的时间词改名是 `config_keys.rs`，指标、标签、告警与 `stat` 快照字段是 `metrics.rs` 与 `observability.rs`，错误码是 `codes.rs`；`docs-check` 据此拦住现行文档、脚本、配置、生产源码的注释与字符串，以及 UPGRADING「改后」代码块里的旧写法。更早的小节提到这个名字时，散文与表格写明它已删除并链接现行小节，「改后」代码块与「迁移」列改成现行写法。

## 测试原则

测试必须通过 API、编译结果、进程行为、协议 round-trip、状态、错误、指标或退出结果证明合同。不得读取产品源码文本、注释或函数拼写来断言实现存在，也不得用生成一段 consumer source string 代替真实 facade package 和行为验证。

Plugin 测试可以通过 facade `testing` feature 使用 `kxed::testing::PluginHarness`，也可以直接通过 `kxed-core` testing feature 使用同一 harness。跨 crate consumer 使用 `cargo xtask package` 从真实 crate tarball 编译默认 `kxed` 组装和 direct `kxed-core`/官方 Plugin 组合：每个 consumer 是 target 目录下的独立工程，只用自己声明的 feature 解析，共用持久的 `package-consumers/target`。

宏的依赖改名 consumer 位于 `crates/macros/tests/fixtures/`，作为 workspace member 共享根 `Cargo.lock`，不维护独立锁文件。每个 consumer 的 `main` 断言由同名 bin 的测试运行，随 gate 的 nextest 执行；gate 的 examples 步另以 default features 检查它们能编译。

修复一类错误时搜索全部同模式位置。新增配置必须进入 typed `ConfigSection` 并覆盖 source precedence、错误脱敏和 fail-closed 测试；新增 Plugin 必须覆盖 dependency、readiness、task ownership、rollback、`begin_drain` 与 `drain` 的两轮顺序和 shutdown。新增不可信输入的解码入口时，同时加 fuzz target 与种子，见下文「Fuzz」。

## 前置工具

新克隆后先运行 `cargo xtask doctor`：它检查下表的工具与 smoke 端口，缺什么一次报全并给出安装命令。`--for gate|release|fuzz|services` 只检查某一类用途要的工具，可以重复给出。gate 与 release 在第一步之前做同样的检查，只核对计划内步骤要用的工具，`cargo xtask gate --only msrv` 不会因为没装 Chrome 而失败。

| 工具 | 用于 | 安装 | 缺失时 |
|---|---|---|---|
| rustup | 全部步骤 | 按 [rustup.rs](https://rustup.rs/) 安装；仓库的 `rust-toolchain.toml` 自动装 Rust `1.98.1`、clippy 与 rustfmt | 无法构建 |
| cargo-nextest | gate 的 `test-build`、`test`，Task SQL 轮次 | `cargo install --locked cargo-nextest` | 该步 FAIL |
| cargo-audit | gate 的 `advisory` | `cargo install --locked cargo-audit` | 该步 FAIL |
| cargo-deny | release 的 `license` | `cargo install --locked cargo-deny` | 该步 FAIL |
| cargo-fuzz | `cargo xtask fuzz run`、`replay`、`cmin`；不进日常 gate | `cargo install cargo-fuzz --version 0.13.2 --locked`；这些命令自动安装 `fuzz/rust-toolchain.toml` 的 nightly | fuzz 命令 FAIL |
| fuzz nightly | gate 的 `fuzz-check` 编译 fuzz workspace | `rustup toolchain install nightly-2026-10-01 --profile minimal`，日期与 `fuzz/rust-toolchain.toml` 一致 | 该步 FAIL |
| vp（Vite+） | gate 的 `browser-check`、`browser-test`、`browser-bundle` 与 `browser-regression` | `curl -fsSL https://vite.plus \| bash` 安装全局 `vp`，它同时管理 Node.js；新克隆后在 `plugins/livecell/engine` 运行 `npm ci` 按 `package-lock.json`（`packageManager` 为 `npm@11.13.0`，`vite-plus` 0.3.0）装依赖 | 该步 FAIL |
| Chrome | gate 的 `test`（fly-tenant 的 `LiveBrowser` 用例）、`browser-test` 与 `browser-regression` | 本机 Chrome；`KXED_BROWSER_CHROME` 指定其他可执行文件 | 该步 FAIL |
| docker | 真实库轮次、`cargo xtask db-outage`、`cargo xtask disk-full` 的容器后端、`cargo xtask perf-smoke --one-vcpu`、`cargo xtask reliability`、release 的 `compose`、`deploy-static` 与 `deploy-template`、verify-all 的 `deploy` 阶段 | Docker Desktop 或 OrbStack | 相关步骤 FAIL；verify-all 的 `deploy` 阶段记 UNKNOWN |
| kubectl | release 的 `deploy-static` 渲染 Kustomize overlay | 各平台的 kubectl 发行包 | 该步 FAIL |
| openssl | release 的 `compose` 与 `deploy-static` 生成测试密钥 | 系统自带或包管理器安装 | 该步 FAIL |

release 的 `deploy-static` 另用 promtool、kubeconform、systemd-analyze、caddy 与 nginx 校验部署资产，并总是带 `KXED_DEPLOY_DOCKER=1` 运行：本机没有、或在 PATH 里却运行失败（例如版本管理器没选版本的 shim）的工具改用固定 digest 的容器，不输出 SKIP。容器镜像本机已有时不访问 registry；Docker Hub 上的 Caddy、NGINX 与 Prometheus 镜像按 `.env` 的 `KXED_SERVICES_REGISTRY` 走镜像源（与[本地测试服务](#本地测试服务)同一个变量，进程环境里已设时以进程环境为准），digest 不变。

gate 的 `cluster-smokes` 默认占用 `default-process-smoke` 的 TCP 8080、9443、7900 与 UDP 9444、7901，以及另外两个 smoke 的 181xx、182xx 端口；计划含这一步时 gate 在第一步之前检查这些端口，被占用就直接失败并写出占用进程。端口被占或要同机并行跑两套 gate 时设 `KXED_SMOKE_PORT_BASE=<端口>`：三个 smoke 的 5 个进程依次占用从它开始的 5 个连续端口块，每块 5 个端口（HTTP、业务 TCP、业务 UDP、cluster、gossip）。

## 本地门禁

仓库固定使用 Rust `1.98.1`。提交前从仓库根目录运行：

```bash
cargo xtask gate
```

它按下面的顺序执行全部步骤，在首个失败处停止，逐步打印 `PASS`/`FAIL` 与耗时，并给出恢复命令。修好之后用 `cargo xtask gate --from <step>` 从失败那一步继续，不必从头重跑；`--only <step>` 只跑一步，`--list` 打印全部步骤名。

`cargo xtask gate` 等价于依次执行：

```bash
cargo xtask gate --only msrv
cargo fmt --all -- --check
cargo test --locked -p xtask
cargo xtask code-shape
cargo xtask manifest-check
cargo xtask docs-check
cargo audit --deny warnings --file Cargo.lock && cargo audit --deny warnings --file fuzz/Cargo.lock && cargo audit --deny warnings --file <target>/advisory/third-party.lock
cargo xtask fuzz check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo clippy --locked -p <package> --no-default-features --features <backend> -- -D warnings
cargo nextest run --no-run --locked --workspace --exclude xtask --all-targets --all-features
cargo nextest run --locked --no-fail-fast --workspace --exclude xtask --all-targets --all-features
cargo test --locked --all-features --doc -p <rustdoc 含代码块的 package>...
cargo check --locked -p 'kxed-example-*' -p kxed-renamed-event -p kxed-renamed-facade -p kxed-renamed-resident -p kxed-renamed-task
cargo xtask guide-check
cd plugins/livecell/engine && vp check && vp test && vp run bundle && test -z "$(git status --porcelain --untracked-files=all -- assets/)"
cargo build --locked -p kxed-example-full-backend -p kxed-example-hello -p kxed-example-fly-tenant && cargo build --locked -p kxed-example-full-backend && cargo build --locked -p kxed-example-livecell-cluster && cargo build --locked -p kxed-example-livecell-foundation
cargo xtask default-process-smoke & cargo xtask livecell-cluster-smoke & cargo xtask task-cluster-smoke & wait
cargo build --locked -p kxed-example-livecell-foundation && KXED__SERVER__HTTP__BIND=127.0.0.1:<空闲端口> target/debug/kxed-example-livecell-foundation & cd plugins/livecell/engine && KXED_TEST_BROWSER_BASE_URL=http://127.0.0.1:<空闲端口> vp test run --config e2e/vite.config.ts
```

第一步 `msrv` 核对三处版本一致：根 `Cargo.toml` 的 `workspace.package.rust-version`（`cargo metadata` 里每个 workspace member 的 `rust_version`）、`rust-toolchain.toml` 的 `channel`，以及当前 PATH 上 `rustc --version` 报告的版本。三者都是 `1.98.1` 才通过。后面的 clippy、test 与 example check 都由这个 rustc 编译，所以它们通过就证明工作区能用 `rust-version` 声明的版本构建，不再单独跑一次 `cargo check`。`rust-toolchain.toml` 是唯一版本来源，xtask 不改写 `PATH` 与 `RUSTUP_TOOLCHAIN`。全局 mise 配了 rust 版本时，mise 导出的 `RUSTUP_TOOLCHAIN` 优先于 `rust-toolchain.toml`，这一步失败并写出实际版本；执行 `mise settings add idiomatic_version_file_enable_tools rust` 让 mise 读取 `rust-toolchain.toml`，或删掉全局配置里的 rust 版本，再用 `rustup show active-toolchain` 核对显示 `1.98.1`。

gate 启动时清除进程环境里全部 `KXED_TEST_*` 变量并打印清除清单，所以 Task 存储用例一律在 SQLite 临时文件上运行，同一 HEAD 的结论不受父 shell 残留变量影响；真实库轮次在 gate 之外按[本地测试服务](#本地测试服务)单独运行。

`manifest-check` 要求根 `[workspace.dependencies]` 登记了的依赖在每个成员里都写 `workspace = true` 继承，同一个包不在各 manifest 里各写一份版本，唯一例外是 crate 为自己的测试打开 feature 的自引用 dev 依赖，它只写 `path = "."`，`cargo package` 才会把它剥掉，写了 `version` 或 `workspace = true` 时同样报违规。

它还按 [仓库布局第 1 节](docs/LAYOUT.md#1-分层和依赖方向) 核对 crate 之间的 normal 与 build 依赖方向（dev 依赖不计），违反时逐条打印 `crate -> 依赖`：

- `kxed-macros`、`kxed-i18n` 不依赖其他成员。
- `kxed-core` 只依赖 `kxed-macros`（为再导出 `#[derive(ConfigSection)]`）。
- `kxed-livecell` 只依赖 `kxed-i18n`。
- `kxed-fabric` 只依赖 `kxed-core`。
- `kxed-task` 只依赖 `kxed-core` 与 `kxed-macros`。
- `kxed-event`、`kxed-presence`、`kxed-resident` 不越过 `kxed-core`、`kxed-fabric` 与 `kxed-macros`。
- `kxed-livecell-sdui` 与 `kxed-livecell-fly` 只依赖下层 livecell crate。
- `plugins/` 下其余官方 plugin 只依赖 `kxed-core` 与其他官方 plugin。
- `kxed-plugin-seaorm-macros` 只被 `kxed-plugin-seaorm` 依赖，`kxed-plugin-settings-macros` 只被 `kxed-plugin-settings` 依赖。
- facade 对官方 plugin 的依赖都是 optional。

它同时要求 facade 的 `seaorm-sqlite`、`seaorm-postgres`、`seaorm-mysql` 各自打开 `kxed-plugin-auth?/storage-<db>`、`kxed-plugin-session?/storage-<db>` 与 `kxed-livecell-fly?/storage-<db>`，只开 `livecell-fly-seaorm` 加驱动的应用才编入认证存储的探测连接复查与 Fly 数据服务的驱动错误分类。crate 内以后端名结尾的 feature 必须写 `storage-<db>`（数据库与 Redis 驱动 crate 除外），每一项都转发依赖同名 feature 的镜像（smoke 的 `task-postgres = ["kxed/task-postgres"]`）放行。

`docs-check` 只读文件、不编译，耗时约 40 秒，规则见上文「文档维护」，目录树的书写规则见 [仓库布局第 11 节](docs/LAYOUT.md#11-文件形状与发布门禁)。

发布 crate 或改动部署配置前另外运行 `cargo xtask release`，选项与 gate 相同。它只保护发布产物与部署配置，不进入日常 gate：

```bash
cargo xtask package
cargo deny --locked check licenses
RUSTDOCFLAGS='-D warnings' cargo doc --locked --workspace --exclude xtask --no-deps --all-features --lib
deploy/compose/validate.sh
tests/deploy/static.sh
cargo xtask release --only deploy-template
cargo xtask perf-smoke
```

`perf-smoke` 是本机可判定的短时性能冒烟：release 构建 `kxed-gates` 与 `kxed-surfaces`，跑 3 次 `kxed-gates --single-process`、16KiB 通道对照与 N=1 的十二个性能面，用同一轮里的比值对照宽松上限；`kxed-gates` 的吞吐与时延门槛（`FAIL_RATE`）按 3 次多数通过，结果、计数或顺序不对（`FAIL_CONTRACT`）任一次即失败。输出 `PERF_SMOKE PASS`、`PERF_SMOKE FAIL` 或 `PERF_SMOKE UNKNOWN`（不在校准画像上、有项未判定），后两者以非零退出并列出各项，判据见 [BENCH 第 3.10 节](docs/BENCH.md#310-perf-smoke)。可选的 `cargo xtask perf-smoke --one-vcpu` 在限 1 个 CPU 的 Linux 容器里跑同一组测量，需要 `KXED_BENCH_DOCKER_IMAGE`，不进 gate、release 与 verify-all，见 BENCH 第 3.10 节的「1 vCPU 容器冒烟」。

`package` 从 `cargo metadata` 取出 workspace 里没有 `publish = false` 的包，一次 `cargo package` 打包，再把 `tests/repo/fixtures/` 下每个 consumer 工程对解包后的 tarball 编译运行，consumer 工程带上根 manifest 的 `[patch.crates-io]`。`license` 按根 `deny.toml` 的许可证白名单检查全部依赖。`rustdoc` 以 `-D warnings` 生成全部 library 的文档，只做 lint，HTML 不发布；日常 gate 不生成 rustdoc HTML，文档示例由 `doctest` 步编译运行。

`deploy-template` 按 [打包自有应用](deploy/README.md#打包自有应用) 的两条最短路径各生成一个临时的 `my-app` 工程（随 build context 带上本工作区的 kxed，锁文件从根 `Cargo.lock` 裁剪），用 `deploy/template/Dockerfile` 构建、运行并检查 `9090` 上的 `/readyz`，结束后删除容器与镜像：默认组合复制 `examples/hello`；注册了 `SecurityPlugin` 的变体开 facade feature `security`，先确认未改的模板在构建期预检报 `security.trusted_proxy.policy is unset`，再把预检前缀换成 `KXED__SECURITY__TRUSTED_PROXY__POLICY=peer` 构建，运行时带同一项；设了 `KXED_SERVICES_REGISTRY` 时 `# syntax` 前端与两个基础镜像从镜像源拉取，模板文本不变。完整发布步骤见 [发布流程](docs/RELEASING.md)。

`--all-targets` 不编译 doctest，所以 rustdoc 示例（包括用 `include_str!` 引入 README 的 crate 文档）由单独的 `--doc` 步骤验证。`cargo test --doc` 对每个 library 串行跑一次 `rustdoc --test`，没有代码块的 crate 也要完整展开一遍，因此 doctest 步骤先扫描 library 源码：doc 注释含代码块，或 `include_str!` 引入的文件含代码块（路径不是字面量时按含有处理）的 package 才进入 `-p` 列表。没有代码块的 crate 产生不了 doctest，覆盖不变。

all-features 与 default features 共用默认 `target/`：feature 组合、profile 与 rustc 版本都进入产物文件名的哈希，两组中间产物并存，交替构建不重编依赖。只有不带哈希的最终二进制（`target/debug/<bin>` 与 `target/debug/examples/<name>`）会被另一组重新链接，所以 `smoke-build` 与三个 smoke 之间不插入 all-features 构建。

`clippy-default` 紧跟 all-features 的 `clippy`，以 default features 对全部 target 再跑一次 clippy：只在某个 feature 下使用的代码，在 default features 下会变成未用告警或缺少符号的编译错误，all-features 的构建看不到这类问题。clippy 不链接最终二进制，插在两个 all-features 步骤之间不影响后面的 smoke。

`clippy-backends` 紧随其后，对带后端 feature 的包逐个后端单独跑 library 的 clippy（`--no-default-features --features <backend>`，`-D warnings`）：`kxed-plugin-seaorm` 的 `postgres`、`mysql`、`sqlite`，`kxed-plugin-auth` 与 `kxed-plugin-session` 的 `storage-postgres`、`storage-mysql`、`storage-sqlite`（session 另有 `storage-redis`），`kxed-task` 的 `storage-postgres`、`storage-mysql`、`storage-sqlite`、`storage-redis`，facade 的 `seaorm-postgres`、`seaorm-mysql`、`seaorm-sqlite`、`task-postgres`、`task-mysql`、`task-redis`，`kxed-livecell-fly` 的 `storage-postgres`、`storage-mysql`、`storage-sqlite`。workspace 里别的成员会打开 sqlite 等后端，前两步 clippy 里 feature 合并之后，只在单后端下出现的 cfg 告警（如只开 `mysql` 的 seaorm）看不到。

清单在 `tools/xtask/src/gate/backend_clippy.rs`，全部组合跑完再汇总失败；xtask 用例反向核对：自己打开外部驱动的 postgres、mysql、sqlite 类 feature 有两个以上的 workspace 成员必须在清单里，并逐个列出这些 feature，只转发给别的成员的 feature 由被转发的包覆盖。它与前两步共用 `target/`，各组合的中间产物按哈希并存。

测试分两步：`test-build` 用 `--no-run` 只构建全部测试 binary，`test` 用同一组参数运行，cargo 判定产物已是最新后直接进入执行，两段分别计时。`kxed-smoke` 以 all-features 构建时编入 `task-postgres`、`task-mysql`、`task-redis` 三个驱动，`crates/smoke/tests/cli/storage_outage.rs` 随之运行，它只用回环端口，不需要真实库；单独运行的命令见 [kxed-smoke README](crates/smoke/README.md)。

example check、`guide-check`、`smoke-build` 与三个 smoke 都用 default features，中间不插入 all-features 命令。`smoke-build` 在 `browser-assets-clean` 之后一次构建三个 smoke 用的 example（livecell 引擎经 `include_str!` 内嵌 `assets/`，所以排在 bundle 之后）；`cluster-smokes` 步随后并发运行 `default-process-smoke`、`livecell-cluster-smoke` 与 `task-cluster-smoke`，三者端口、进程与临时目录互不重叠，全部结束后汇总失败。`default-process-smoke` 在两个进程 smoke 之后对 fly-tenant 运行一次 `config check` 预检，要求按 [Fly 教程的接线](docs/FLY-GUIDE.md#接线) 写的应用预检以 0 退出。三个原步名仍可用 `--only` 单独运行。

教程代码由 `guide-check` 步编译验证：`tools/xtask/src/guide_check/catalog.rs` 按文件名发现 [`docs/guide/`](docs/guide/README.md) 下的每篇 `NN-<主题>.md`（编号必须从 01 连续），再加上 [`docs/FLY-GUIDE.md`](docs/FLY-GUIDE.md) 与 [`docs/LIVECELL-COMPONENT.md`](docs/LIVECELL-COMPONENT.md) 两份单文件教程，每份按固定句式重建成一个独立工程，写到 `target/guide-check/<name>`（分篇的 `<name>` 是 `guide-<文件名>`，如 `guide-04-tasks`；每次先清空）。`cargo xtask guide-check` 不带参数时跑全部教程，改一篇时用 `cargo xtask guide-check --only docs/guide/04-tasks.md` 只验这一篇，`--only` 可重复给出。各工程的 package 名不能重复。

重建时把 `[dependencies]` 与 `[dev-dependencies]` 里的 `kxed` 改成指向 `crates/kxed` 的 path 依赖并带上根 manifest 的 `[patch]` 与 `[profile]`，复制根 `Cargo.lock` 后执行 `cargo check --offline --all-targets`（带验证节的工程用 `cargo build --offline --all-targets`），教程的 `#[cfg(test)]` 测试模块一并编译，构建目录是共用的 `target/guide-check/cargo-target`。复制来的 lock 必然要增删条目，`--locked` 会拒绝，`--offline` 保证只用 lock 里已有的版本。工程里有 `#[cfg(test)]` 模块时，编译之后再执行一次 `cargo test --offline`，教程让读者运行的测试因此真的执行；外层 shell 的 `KXED*` 变量在这一步清掉。

识别的句式是：

- 「新建 `P`：」新建文件。
- 「在 `P` 末尾追加……：」追加到已新建的文件。
- 「……`P` 的完整内容是：」「`P`：」「写 `P`：」与以文件路径结尾的标题（如 `## N. P`、`### 1.3 src/main.rs`）给出整份文件，fence 上方紧挨的 `<!-- 不编译：理由 -->` 注释行不算标记行。
- 「`P` 加……：」是示意片段，之后必须出现同一文件的完整内容。
- 不含文件路径的标记行之后的片段跳过。

标记行提到文件路径却不属于以上句式、追加到未新建的文件、片段没有被完整内容覆盖、`src/*.rs` 没有在最终 `src/main.rs` 里 `mod` 声明，都直接报错并给出行号。标记行里第一个带扩展名的反引号词被当作文件路径，`database.url` 这类配置键也算，所以配置键与文件路径不要写在同一个标记行里。改教程时沿用这些句式，`cargo test --locked -p xtask` 会先在解析层验证全部教程。

除最终工程外，每个二级标题结束时自洽的中间工程也各编译一次。带验证块的节还会运行：该节的验证跑在本节结束后第一个自洽的工程上，这份工程改用 `cargo build --offline` 构建，然后按顺序执行验证步骤，输出与教程写的预期输出不一致即失败。验证步骤由代码块 info string 上的标记给出，标记集合是封闭的：

| 标记 | 作用 |
|---|---|
| ```` ```bash run ```` | 若干 `KEY=VALUE` 后接 `cargo run`，启动构建好的 binary；与已在运行的进程 HTTP 地址相同时先停掉旧进程，即「改配置后重启」 |
| ```` ```bash exec ```` | 在工程目录用 `sh -c` 执行，退出码非零即失败；`websocat ws://...` 由 guide-check 自带的 WebSocket 客户端代替，本机不需要装 websocat；`cargo run -- <command>` 换成已构建的 binary 执行，用于验证应用自带的运维命令 |
| ```` ```text input ```` | 紧跟 `websocat` 命令，每行作为一个文本帧发送 |
| ```` ```text output ```` | 上一条 `exec` 的预期输出，逐行比对，行尾空白与末尾空行不计；`<n>` 匹配一个正整数 |
| `<!-- guide-check: stop 127.0.0.1:<port> -->` | 停掉 HTTP 监听在该地址的进程 |

一节没有 `run` 时先按零配置 `cargo run` 起一个进程。执行命令前等全部新起的进程 `/readyz` 返回 200；节末逐个 SIGTERM，进程必须干净退出。教程写死的 `127.0.0.1` 端口逐个换成本轮预留的空闲端口，命令、环境变量与 WebSocket 地址用同一张映射，没写端口变量的进程补上框架零配置的三个监听地址，因此 guide-check 可以与 gate 的其他步骤并发。标记行以「预期」开头的 `text` 块必须带 `output` 标记，未知标记、`input` 或 `output` 前面没有 `exec` 都报错并给出行号。进程日志与命令输出写在 `target/guide-check/logs/<name>/section-<NN>/`，失败时报错里带进程日志末尾。

首个失败处停止并报告，不跳过后续门禁再汇总。各步骤的补充说明：

- `vp` 是 `plugins/livecell/engine` 的 browser toolchain 入口，只在该目录下运行：`vp check` 执行 Oxfmt 与 Oxlint，`vp test` 执行 Vitest，`vp run bundle` 从唯一入口 `plugins/livecell/engine/browser/index.ts` 产出 `plugins/livecell/engine/assets/runtime.js` 与 source map。
- bundle 必须与仓库内 `assets/` 逐字节一致。`git status --porcelain --untracked-files=all -- assets/` 非空表示提交里少了 bundle 产物，改动的已跟踪文件与新产出的未跟踪文件都算。
- `browser-regression` 步由 xtask 在空闲端口启动 `examples/livecell-foundation`，用 playwright-core 驱动本机 Chrome（`KXED_BROWSER_CHROME` 可指定可执行文件）跑 `e2e/`：每个页面在亮色、暗色与 375px 移动视口下不得有脚本错误、失败请求、横向溢出和 axe-core WCAG 2.1 AA 违规，另外覆盖 morph、导航、表格搜索、Resource 保存、主题切换与 runtime 体积和 morph 耗时预算；`plugins/livecell/engine/e2e/widgets.test.mjs` 在 `/widgets` 与 `/plan` 上逐项操作通知自动消失、快捷键、页签键盘导航、Spoiler、倒计时、全局搜索、live 折叠面板、复制按钮、图片与头像失败占位、树形表格半选和行拖拽重排，断言 DOM、发出的报文、URL、焦点或剪贴板，并要求整页没有 CSP 违规。同一步还对临时 SQLite 库运行 `examples/fly-tenant` 的 `migrate up` 与 `db seed`、启动一个进程，`plugins/livecell/engine/e2e/fly-users.test.mjs` 在上面走成员页的角色下拉与角色显示名、「（你）」标记和用户管理页的密码确认与开通租户，`plugins/livecell/engine/e2e/dashboard-loading.test.mjs` 断言首页仪表盘的首屏 HTML 里卡片是加载态、页面连上后读数填入。

  `plugins/livecell/engine/e2e/fly-panel.test.mjs` 在 fly-tenant 的 Panel 顶栏用全局搜索按引用号找到订单并用键盘打开，另一个租户搜同一个引用号得到「没有结果」，再从铃铛打开种子写入的欢迎站内信，全部标为已读后未读数消失。
- `cargo xtask livecell-cluster-smoke` 是唯一启动两个真实 OS 进程的 Livecell 门禁，覆盖 Pinned 归址转发、共享存储上传与 owner SIGKILL 后的重挂，workspace test 里的同进程 scripted peer 不能替代它。
- `cargo xtask task-cluster-smoke` 用两个 `examples/full-backend` 进程和共享数据库验证 lookup/status/result/cancel、经 Fabric 转发执行的亲和 Task 写检查点与推迟、执行者 SIGKILL 后同一任务接管完成、Cron 取消不复活，以及原调度进程退出后计划继续触发。

`test` 步用 nextest（`cargo install cargo-nextest --locked`）：`cargo test` 逐个串行运行约一百个测试 binary，nextest 跨 binary 并行，并在 `--no-fail-fast` 下一次给出全部失败清单。nextest 不执行 doctest，rustdoc 示例由紧随其后的 `doctest` 步验证，单独诊断时用 `cargo xtask gate --only doctest`。比较覆盖时按测试清单计数，不累加测试子进程重复输出的结果。命令语义见 [Cargo test](https://doc.rust-lang.org/cargo/commands/cargo-test.html) 和 [Nextest](https://nexte.st/)。

根 `Cargo.toml` 的 `[profile.dev]` 使用 `line-tables-only`，依赖包关闭 debug info；`[profile.test]` 完全关闭 debug info，省掉每个测试二进制的 dsymutil，代价是 backtrace 帧没有行号，断言与 panic 的 file:line 不受影响。调整这两项会触发重新构建，不作为临时加速手段。

门禁里最贵的是 `--all-features` 的 clippy、test-build 与 test，以及 default features 的 example check 与 `guide-check`。同一轮工作里它们只跑一次：接线阶段只跑 `cargo check`，完整门禁放在最后一次性执行，中间不要提前跑一遍再被后续改动作废。失败后用 `cargo xtask gate --from <step>` 续跑，不要重新执行整条。

下表是各步的典型耗时，都是 Apple M5 Max（18 核）上的增量构建：`target/` 里已有上一轮的产物，只重编改动过的 crate。新克隆或依赖升级后的首次构建要慢得多，不适用这张表。标「第 w 批」的取自 [命名第 w 批记录](docs/verification/2026-10-20-c257bae2-naming-w.md#结果)（`c257bae2` 上的运行，其中 `browser-test` 取自修复并入前的树），未标的 `msrv`、`fmt`、`xtask-test`、`code-shape`、`browser-check`、`browser-bundle`、`browser-assets-clean` 取自 2026-10-03 三次 gate 的 `--- gate summary ---` 行。`manifest-check` 只读一次 `cargo metadata`，没有单独计时。

| 步骤 | 耗时 | 步骤 | 耗时 |
|---|---:|---|---:|
| `msrv` | 1s 以内 | `doctest` | 39s（第 w 批） |
| `fmt` | 2s | `examples-and-guides` | 200s（`examples` 12s，`guide-check` 200s，第 w 批） |
| `xtask-test` | 6s | `browser-check` | 1s |
| `code-shape` | 1s 以内 | `browser-test` | 12s（第 w 批） |
| `manifest-check` | 1s 以内 | `browser-bundle` | 1s 以内 |
| `docs-check` | 90s（第 w 批） | `browser-assets-clean` | 1s 以内 |
| `advisory` | 9s（第 w 批） | `smoke-build` | 61s（第 w 批） |
| `fuzz-check` | 10s（第 w 批） | `cluster-smokes` | 26s（`task-cluster-smoke` 最长，第 w 批） |
| `clippy` | 27s（第 w 批） | `browser-regression` | 139s（第 w 批） |
| `clippy-default` | 17s（第 w 批） | 合计 | 约 14 分钟 |
| `clippy-backends` | 50s（第 w 批） | | |
| `test-build` | 50s（第 w 批） | | |
| `test` | 94s（第 w 批） | | |

`target/` 是可重建缓存。仓库只用一个 `target/`，另有 `target/guide-check/cargo-target`、`target/package-consumers/target` 两个独立 workspace 的构建目录与 nightly 的 `fuzz/target`；guide-check、package-consumers 与 `readme-consumer` 以 `CARGO_INCREMENTAL=0` 构建，不积累 incremental 缓存。cargo 不回收旧产物，升级 `rust-toolchain.toml` 后或占用过大时直接 `cargo clean`（或只删 `target/debug/incremental`），接受一次全量重编。临时实验与 worktree 不新建 `CARGO_TARGET_DIR`：每个 worktree 用自己的默认 `target/`，删除 worktree 时一并删除。

依赖门禁是 gate 的 `advisory` 步骤，可用 `cargo xtask gate --only advisory` 单独运行。它需要 `cargo install cargo-audit --locked`，工具缺失时该步骤为 `FAIL`。步骤固定为：

```bash
cargo audit --deny warnings --file Cargo.lock
cargo audit --deny warnings --file fuzz/Cargo.lock
cargo audit --deny warnings --file <target>/advisory/third-party.lock
```

第三条审计 `third_party/` 的补丁副本：它们以 path 包进入依赖图，lockfile 里没有 registry source，`cargo audit` 会跳过，所以 xtask 按补丁的上游名与版本合成一份只含 crates.io source 的 lockfile 写到 `target/advisory/third-party.lock`。三次审计都不带 `--ignore`；`--deny warnings` 让 unmaintained、unsound 与 yanked 和 vulnerability 一样判 `FAIL`。依据与处置清单见 [`SECURITY.md`](SECURITY.md)。

`fuzz-check` 紧跟 `advisory`，运行 `cargo xtask fuzz check`，分四部分。第一部分核对锁：根锁与 fuzz 锁各跑一次 `cargo metadata --locked --all-features` 并做子集比对，耗时约 0.5 秒。同名包落在同一 semver 兼容段（1.x 看 major，0.y 看 minor，0.0.z 看 patch）时，版本与 source 都必须与根锁一致；根锁里没有同兼容段的包算 fuzz 独有，放行。

第二部分核对格式：gate 的 `fmt` 步是 `cargo fmt --all`，不覆盖被 exclude 的 `fuzz/`，这里在仓库根另跑 `cargo fmt --manifest-path fuzz/Cargo.toml --all -- --check`，rustfmt 与 `fmt` 步是同一个 toolchain。有差异时这一步失败，运行去掉 `-- --check` 的同一命令修正。

第三部分按本机平台读 fuzz workspace 的依赖图（`cargo metadata --filter-platform <host>`），从 `kxed-fuzz` 沿普通依赖边走到的包里，lib 声明了 cdylib 的报 FAIL：`cargo fuzz` 给依赖也加 sancov 插桩，cdylib 链接时缺 libFuzzer 运行时符号，全部 target 都编译失败，`be9c220c` 之前 `object_store` 的 `aws` feature 带进的 `crc-fast` 就是这样。

第四部分在 `fuzz/rust-toolchain.toml` 的 nightly 上运行 `cargo check --locked --manifest-path fuzz/Cargo.toml --bins --tests`，产物在 `fuzz/target`，类型检查全部 fuzz target 与 `fuzz/tests` 的种子、回归测试，被测 crate 改了解码入口而 harness 没跟上时在这一步失败。`cargo check` 不链接，cdylib 之外的链接失败（例如缺系统库）要到 `cargo xtask fuzz replay` 或 `run` 才暴露；它也不运行 libFuzzer、不执行种子与回归样本，这两项由 `cargo xtask fuzz run` 与 `replay` 完成。

这个 nightly 由 gate 的前置工具检查核对，缺失时按 [前置工具](#前置工具) 表的安装命令补装。

### Fuzz

`fuzz/` 是 nightly 独立 workspace（package `kxed-fuzz`，`fuzz/rust-toolchain.toml` 固定 `nightly-2026-10-01`），全部 target 由 `cargo xtask fuzz list` 列出。日常 gate 只经 `fuzz-check` 编译它们，运行不进日常 gate：

```bash
cargo xtask fuzz list
cargo xtask fuzz lock
cargo xtask fuzz check
cargo xtask fuzz run [--seconds N] [--target T]... [--jobs K]
cargo xtask fuzz replay
cargo xtask fuzz cmin --target T
```

| 命令 | 作用 |
|---|---|
| `list` | 列出 `fuzz/Cargo.toml` 的 `bin` target |
| `lock` | 从根锁派生 `fuzz/Cargo.lock` |
| `check` | 核对 fuzz 锁与根锁一致、fuzz workspace 的格式，再在 nightly 上 `cargo check` 全部 target 与测试，即 gate 的 `fuzz-check` |
| `run` | 先在 nightly 下跑 `cargo test --locked --manifest-path fuzz/Cargo.toml`：校验种子并写出到 `fuzz/corpus/<target>/`，`fuzz/tests/regressions.rs` 回放全部回归样本；再逐个 target 运行；`--seconds` 默认 60，`--jobs` 默认 CPU 数的一半 |
| `replay` | 用 cargo-fuzz 把 `fuzz/regressions/<target>/` 下每个文件各执行一次 |
| `cmin` | 最小化一个 target 的 corpus |

`list`、`run`、`replay`、`cmin` 都先要求 fuzz 锁是新的。运行参数是 `-timeout=10 -rss_limit_mb=2048 -print_final_stats=1`，日志写到 `fuzz/logs/<target>.log`，产物固定在 `fuzz/target`。以下任一成立即 FAIL：本轮新出现 `crash-`、`timeout-`、`oom-` 或 `leak-` 文件；退出码非零；`stat::number_of_executed_units` 低于 200 × seconds。macOS 上以 `-s none` 构建，Linux 上以 `-s address`（ASan）构建，原因见 [`SECURITY.md`](SECURITY.md)。

新增 target：

1. 在 `fuzz/Cargo.toml` 顶部的 `bin` 数组按名字顺序加一行（`test = false`、`doc = false`、`bench = false`）。
2. 在 `fuzz/src/lib.rs` 的 `TARGETS` 登记，并在 `kxed_fuzz::seeds()` 加至少一个能被接受的种子；`fuzz/tests/seeds.rs` 校验这两项。
3. 按需加 `fuzz/dict/<target>.dict`（存在即传 `-dict=`）与 `[package.metadata.kxed-fuzz.max-len]` 下的 `<target> = <正整数>`（默认 4096）。
4. 改完 `fuzz/Cargo.toml` 后运行 `cargo xtask fuzz lock`，并在所有根锁变动之后再派生最后一次。

被测入口由各 crate 的 `fuzz` feature 打开的 `#[doc(hidden)] pub mod fuzz_entry` 提供，签名为 `fn(&[u8]) -> bool`。postcard 接受冗长 varint，同一个值有多种字节编码，postcard 解码 target 用「重编码后再解码得到同值」判定，不用「重编码与原输入逐字节相等」。fuzz 发现的崩溃在所属 crate 补最小化输入单测，样本放进 `fuzz/regressions/<target>/`。依赖拉进 sqlx-core 时 `fuzz/Cargo.toml` 要镜像根 manifest 的 `[patch.crates-io]` 项，路径改成 `../third_party/sqlx-core`；`kxed-chitchat` 与 `kxed-fred` 是根 `[workspace.dependencies]` 里改名的 path 依赖，fuzz 经被测 crate 的依赖自动解析到副本，不需要补丁项。

改动解码入口或 fuzz target 时，用 `cargo xtask fuzz run --target <name>` 在本机跑改动涉及的 target（默认 60 秒）；全部 target 的每轮运行由 `verify-all` 的 `fuzz` 阶段完成，每个 target `--fuzz-seconds` 秒（默认 60）。发布前另跑两项，结果按 revision 写进 `docs/verification/` 并登记索引：

1. 长时间 fuzz：本机 `cargo xtask fuzz run --seconds 1200`。
2. ASan fuzz：在 Linux 上运行 `cargo xtask fuzz run --seconds 60`，xtask 在 Linux 上自动以 `-s address` 构建。macOS 主机在 OrbStack Linux 容器里运行，容器内需要 `fuzz/rust-toolchain.toml` 的 nightly 与 cargo-fuzz，记录写明容器镜像与 `uname -a`。

没有这两份记录的 revision，长时间 fuzz 与 ASan 结论是 `UNKNOWN`，见 [`SECURITY.md`](SECURITY.md)。

### 宏诊断快照

宏与 `diagnostic::on_unimplemented` 的编译报错由 trybuild 快照固定，改动报错文案、宏参数或公开错误类型后要重新生成 `.stderr`，再逐条读 diff 确认只有预期的变化：

| 目录 | 内容 | 由哪个 feature 组合编译 |
| --- | --- | --- |
| `crates/kxed/tests/ui/fail/` | 与 feature 无关的宏报错 | default 与 `--all-features` 都编译，两者输出必须相同 |
| `crates/kxed/tests/ui/fail_all_features/` | rustc 的实现清单或路径缩写随选入 crate 变化的报错 | 只在 auth、authz、cache、seaorm-sqlite 同时选入时编译，快照取自 `--all-features` |
| `plugins/seaorm/tests/ui/fail/` | `#[audit]` 的报错 | `kxed-plugin-seaorm` 自己的测试 |

```bash
TRYBUILD=overwrite cargo test --locked -p kxed --all-features --test macro_ui
TRYBUILD=overwrite cargo test --locked -p kxed-plugin-seaorm --test audit_ui
```

这两条只用来重新生成快照，`overwrite` 模式下输出漂移也照样通过，不能作为 PASS 证据。校验快照与当前输出一致用不带 `TRYBUILD` 的同一条命令（如 `cargo test --locked -p kxed --all-features --test macro_ui`），验证记录写它的结果；重新生成过时另记 `git diff` 的结论。

第一条同时刷新 `fail/` 与 `fail_all_features/`。只在 default features 下运行 `macro_ui` 时 `fail_all_features/` 不编译，要到 gate 的 all-features `test` 步才会发现快照过期。某个 `fail/` 用例在两种组合下输出不同时，把它移到 `fail_all_features/`。文档引用的报错原文以快照为准。

### README consumer

README「快速开始」的工程由 `readme-consumer` 在仓库外验证，不进日常 gate，由 verify-all 的 `readme-consumer` 阶段运行。它从 git 拉取依赖，所以 commit 必须已推送：

```bash
cargo xtask readme-consumer --rev <已推送的 commit> --out <仓库外目录>
```

命令取 README「快速开始」的第一个 toml 与 rust 代码块生成工程，给每个指向本仓库的 git 依赖与补丁补上同一个 `rev`，再 `cargo build`、把 HTTP 与运维端口绑到回环的空闲端口启动它，`GET /` 返回 200 后以 SIGTERM 停止并要求干净退出，验证默认组合不带补丁表的用户路径；「快速开始」的代码块带 `[patch.crates-io]` 或 fence 里已经写了 `rev` 时报错。加 `--patch-guard` 时命令给工程加上 `task-postgres` 并直接 `cargo check`：先证明不带补丁表时编译失败且报错指向 `REQUIRES_KXED_PATCH_CRATES_IO_IN_ROOT_CARGO_TOML`，再追加 README「依赖补丁」的补丁表证明编译通过。发布流程中的位置见 [发布流程](docs/RELEASING.md)。

真实库轮次（[本地测试服务](#本地测试服务)）、可靠性场景（[可靠性聚合](#可靠性聚合)）与 fuzz 都不进日常 gate，改动对应范围时在本机运行，结果按 revision 记入 `docs/verification/`；发布前的长时间 fuzz 与 ASan fuzz 见上文 [Fuzz](#fuzz)。

## 可靠性聚合

发布前在 Linux root 环境运行：

```bash
cargo xtask reliability
```

`--only <step>` 运行单步，`--list` 打印步骤名。各步互相独立，不在首个失败处停止，全部跑完后输出 `--- reliability summary ---`，每步一行 `PASS`、`FAIL` 或 `UNKNOWN`：

| 步骤 | 前提 |
|---|---|
| `freeze-linux` | Linux；以 `cargo clippy -p kxed --features testing --lib --tests -- -D warnings`、`cargo nextest run -p kxed --features testing --lib -E 'test(/testing::freeze/)'` 与 `cargo test -p xtask freeze` 编译并运行冻结前读 `/proc` 的写锁检查，后面各步的冻结都依赖它 |
| `resident-orchestrator` | release 构建；Resident 稳态、冻结、crash 接管与分区场景，见 [BENCH 第 3.5 节](docs/BENCH.md#35-resident-多进程门禁) |
| `task-partition` | `KXED_BENCH_TASK_DATABASE_URL` 指向共享数据库；网络切断需要 docker 或 ssh 放置的 netfilter；数据源分区只在 docker 放置下运行，URL 主机必须是数据源在放置网络上的 IPv4 地址 |
| `db-outage` | docker；黑洞故障需要 `KXED_DB_OUTAGE_NETFILTER_IMAGE`；覆盖 Fred 的 `TCP_USER_TIMEOUT` 需要 Linux 上以 `KXED_DB_OUTAGE_DOCKER_NETWORK` 直连容器地址，见 [RELIABILITY 的 C4](docs/RELIABILITY.md#c4-数据源断连与恢复) |
| `slow-disk` | Linux，root 或无密码 sudo；非 root 时挂载、冻结与卸载经 `sudo -n` 执行，挂载后把卷 chown 给当前用户 |
| `disk-full` | 本机进程；`sqlite` 在 Linux 上需要 root 或无密码 sudo 挂 tmpfs，macOS 建 RAM disk；`pg`、`mysql`、`mysql-binlog`、`tidb`、`redis`、`valkey` 需要 docker，自建并删除带 tmpfs 数据卷的 `kxed-c4-*` 容器（`tidb` 是 PD、TiKV 与 TiDB 三个容器）；单独运行写 `disk-full <后端>`，见 [RELIABILITY 的 C5b](docs/RELIABILITY.md#c5b-磁盘写满) |
| `mixed-cluster` | 本机多进程；PATH 上需要 `sqlite3`，用来持共享库的写锁，见 [RELIABILITY 的 C6](docs/RELIABILITY.md#c6-全能力混合负载) |
| `rooms-cluster`、`shutdown-load` | 本机多进程 |
| `fly-cluster` | 本机多进程段（`cargo xtask fly-cluster host`）；分区段（`cargo xtask fly-cluster partition`）需要 docker 与 `KXED_FLY_CLUSTER_NETFILTER_IMAGE`（`docker compose --profile tools build netfilter` 构建的 `kxed-test-netfilter:local`），未设置时记 UNKNOWN；分区段先在 `KXED_FLY_CLUSTER_RUST_IMAGE`（默认 `<KXED_SERVICES_REGISTRY 或 docker.io>/library/rust:1.98.1-bookworm`）里构建 fly-tenant，首次构建可先单独运行 `cargo xtask fly-cluster linux-build`；完整用法 `fly-cluster [host\|partition\|linux-build]`，见 [RELIABILITY 的 C3](docs/RELIABILITY.md#c3-fly-多租户后台) |
| `upgrade-mix` | docker；`KXED_UPGRADE_MIX_BASE` 设为上一份收口 revision，并先用 `cargo xtask upgrade-mix build <rev>` 分别构建基线与 HEAD 的 image |

| 结果 | 退出 |
|---|---|
| 全部 PASS | 0 |
| 有 FAIL | 非零，报 `reliability failed: <步骤>` |
| 没有 FAIL 但有 UNKNOWN | 非零，报 `reliability incomplete: <步骤 (原因)>`；UNKNOWN 不算通过 |

`freeze-linux` 与 `slow-disk` 在 macOS 主机进程里总是 UNKNOWN，所以这条命令直接在 macOS 上运行时总是非零退出。macOS 上改在 OrbStack 的 `--privileged`、`--network host`、`--pid host` 容器里以 root 运行，挂载 `/var/run/docker.sock`，Resident 与 Task 分区用 docker 放置；容器配置、变量与结果见 [2026-10-04 Linux 记录](docs/verification/2026-10-04-65070a3a-linux.md)。

## 收尾验证

仓库没有托管 CI，发布前与定时运行的统一入口是：

```bash
cargo xtask verify-all
```

它依次运行九个阶段，阶段内部的失败不打断后续阶段：

| 阶段 | 内容 |
|---|---|
| `gate` | 完整 `cargo xtask gate` |
| `release` | 完整 `cargo xtask release`，含 perf-smoke；perf-smoke 的每个比值、上限、S16 预算与每次 `kxed-gates` 的结局写进记录的「perf-smoke 明细」 |
| `bench` | 约 20 分钟的本机 release 门禁子集，判据见 [BENCH 第 5 节](docs/BENCH.md#5-可重复运行命令)：`cargo build --locked --release -p kxed-bench --bins` 后依次运行完整 `kxed-gates`（含 N=1/2/4/8/10 容量 sweep）、`KXED_BENCH_FABRIC_N=10 kxed-fabric-orchestrator`、N=1 的 `kxed-surfaces S4 S6 S8 S9 S11 S13 S17 S19 S20 S24`（每面 2s、3 次）与 3 次 `kxed-saturate L17 L49-search`；每个 binary 一步，输出成功标记且退出码为 0 才 PASS；`kxed-surfaces` 打印 `SURFACES THRESHOLDS UNKNOWN`（本机放置不判 N=1 下限）时另记 `kxed-surfaces N=1 floors` 一行 UNKNOWN，本机的 verify-all 因此以非零退出。判定行写进记录的「bench 明细」。不需要测试服务 |
| `deploy` | 按 HEAD 构建 `kxed-full-backend:local`（`--build-arg KXED_REVISION`，不加 `--pull`，基础镜像本机已有时不访问 registry；设了 `KXED_IMAGE` 时改用该 image 不构建），要求 image 的 `org.opencontainers.image.revision` 等于 HEAD，再依次跑 `deploy/compose/smoke.sh` 的 `n1`、`nginx`、`caddy`、`split`、`full-stack`、`tests/deploy/container-smoke.sh` 与 `tests/deploy/ec2-proxy-smoke.sh`，拓扑与 EC2 proxy 引用的第三方镜像设了 `KXED_SERVICES_REGISTRY` 时按原 digest 从镜像源拉取，Compose 拓扑经临时 override 换镜像引用，`compose.yaml` 不改；Docker 不可用时每步记 UNKNOWN；最后照 [打包自有应用](deploy/README.md#打包自有应用) 的默认组合与注册了 `SecurityPlugin` 的两条路径各构建一个 image 并检查 `9090` 上的 `/readyz`（`template` 一步，与 release 的 `deploy-template` 相同），它自己构建 image；image 步失败时 `template` 以外的各步记 UNKNOWN |
| `services-up` | 构建轮次用的工具镜像，启动 `pg`、`mysql`、`redis`、`rustfs` 与 `search` profile 的五个检索引擎（选了 tidb 时加 `tidb`），建 bucket 与 TiDB 测试库 |
| `rounds` | `--sql` 与 `--kv` 选中的每个后端都跑一遍它参与的真实库轮次，另跑 `upload-s3`、`search-engines`、`redis-cluster` 与 `redis-sentinel`；`.env` 没有 `KXED_SERVICES_S3_SECRET_KEY` 时 `upload-s3` 记 UNKNOWN，其余照跑；本次运行含 `services-up` 时，轮次结束后 `docker compose stop` 这些共享服务（保留数据卷） |
| `fuzz` | `cargo xtask fuzz run`，每个 target `--fuzz-seconds` 秒 |
| `reliability` | `cargo xtask reliability` |
| `readme-consumer` | `git fetch origin` 后确认 HEAD 已在 origin 的某个分支上，再在仓库外的临时目录运行 `cargo xtask readme-consumer --rev <HEAD>`（见 [README consumer](#readme-consumer)）；连不上 origin 或 HEAD 未推送时记 UNKNOWN |

| 选项 | 作用 |
|---|---|
| `--only <phase>`、`--skip <phase>` | 只跑或跳过某个阶段，两者不能同时给 |
| `--sql pg,mysql,tidb`、`--kv redis,valkey` | 轮次覆盖的后端，缺省全选 |
| `--fuzz-seconds <n>` | 每个 fuzz target 的运行秒数 |
| `--allow-dirty` | 工作区有未提交改动时仍运行，记录里注明工作区不干净；不给时直接拒绝，结论不会归到错误的 revision |

运行中的记录写在 `target/verify-all/`，开跑时选中的阶段先记 `UNKNOWN`，每个阶段结束后用该阶段的结果更新；运行中断时，开跑时打印的那份文件保留已完成阶段的结论，结论栏写明哪些阶段未完成，`docs/` 下不留半成品，gate 的 docs-check 不会扫到它。全部阶段结束后才写成 `docs/verification/<日期>-<短 revision>-verify-all.md` 并登记到索引。每步一行 `PASS`、`FAIL`、`UNKNOWN` 或 `SKIP`（步骤名在第一列、结论在第二列），附工具版本与镜像 ID；FAIL、UNKNOWN 等行与结论栏链到 [已知问题](docs/KNOWN-ISSUES.md#release-and-verify-all) 的 verify-all 一行；有 FAIL 或 UNKNOWN 时以非零退出。索引行只写 revision 与「结果计数」，计数按记录各表第二列数出，未通过的步骤留在记录里。

用 `--only` 或 `--skip` 只跑部分阶段时是局部运行：`--only` 的记录文件名带上所跑阶段（如 `-verify-all-rounds.md`），多阶段的局部运行按跳过的阶段命名（如 `-verify-all-reliability-skipped.md`），都不覆盖同一 revision 的完整记录；结论栏写明「局部运行」与所含阶段，没选中的阶段并入「未选中的阶段」一表，退出时打印的也不是整体 PASS。含 gate 或 release 的运行登记在索引的「verify-all 运行」节，只跑 readme-consumer 的登记在「readme-consumer 局部运行」节，其余局部运行登记在「其他 verify-all 局部运行」节。同一时刻只能有一个 verify-all 运行，锁文件是 `target/verify-all.lock`。

提交发布出的记录时，`docs/FAULT-MATRIX.md` 中首列点名了记录里已 PASS 的步骤（如 `browser-regression`、`task-sql`）、仍链着更早记录的格子，要在同一提交里改链到新记录，否则 docs-check 的「链最新 PASS 证据」规则失败。

定时运行用本机调度器。Linux 的 crontab，每天凌晨 3 点：

```bash
0 3 * * * cd /path/to/kxed && cargo xtask verify-all --skip reliability >> target/verify-all.log 2>&1
```

macOS 用 launchd，把下面的 plist 存成 `~/Library/LaunchAgents/dev.kxed.verify-all.plist` 后 `launchctl load` 它：

```xml
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>dev.kxed.verify-all</string>
  <key>WorkingDirectory</key><string>/path/to/kxed</string>
  <key>ProgramArguments</key>
  <array><string>/bin/zsh</string><string>-lc</string><string>cargo xtask verify-all --skip reliability</string></array>
  <key>StartCalendarInterval</key><dict><key>Hour</key><integer>3</integer><key>Minute</key><integer>0</integer></dict>
  <key>StandardOutPath</key><string>/path/to/kxed/target/verify-all.log</string>
  <key>StandardErrorPath</key><string>/path/to/kxed/target/verify-all.log</string>
</dict>
</plist>
```

macOS 上 `reliability` 的 `freeze-linux` 与 `slow-disk` 总是 UNKNOWN，定时任务因此跳过这一阶段，改在 Linux 上按上一节运行。生成的记录要提交才算存档，定时任务只负责运行。

## 本地测试服务

ignored 测试与本机诊断用的数据库、KV 和检索引擎由仓库根 `compose.yaml`（project `kxed-test`）统一提供，端口只绑 `127.0.0.1:25xxx`。部署用的 Compose 拓扑在 `deploy/compose/`，与它无关。

先准备口令：把 `.env.example` 复制为 `.env`，每个口令用 `openssl rand -hex 24` 生成；口令只允许 `[A-Za-z0-9._~-]`，这样放进 URL 和 shell 都不需要转义。走镜像源时把 `KXED_SERVICES_REGISTRY` 改成镜像前缀，release 的 `deploy-static` 与 `verify-all` 的部署 smoke 在进程环境没有它时也从这里读。`.env` 不进版本库，只由 Compose 与 xtask 读取，不要让 shell、direnv 或 mise 自动加载它。

| 命令 | 启动的服务（端口） | 用途 |
|---|---|---|
| `docker compose up -d --wait` | `pg`（25432）、`mysql`（25306）、`redis`（25379） | Task SQL、SeaORM、auth、Fly、Search 同步、plugin-stack、session、redis 与 security-shared 轮次 |
| `docker compose --profile task up --detach --wait --force-recreate --renew-anon-volumes task-redis task-valkey` | `task-redis`（25380）、`task-valkey`（25381） | Task 的 Redis/Valkey 轮次。套件会 SIGKILL、pause 和重启容器，每轮都用这条命令重建，拿到本轮专用的干净实例 |
| `docker compose --profile redis-cluster up -d --wait --force-recreate -V <节点>` 后 `docker compose --profile redis-cluster run --rm redis-cluster-init` | `redis-cluster-1` 至 `-6`（25391-25396），共享 `redis-cluster-net` 的 network namespace | Redis、Cache、Security 与 Session 的 cluster 轮次，3 主 3 从；节点向客户端和彼此公布 `127.0.0.1:<端口>`，`redis-cluster-init` 建集群并等到每个节点 `cluster_state:ok` |
| `docker compose --profile redis-sentinel up -d --wait --force-recreate -V <节点>` | `redis-sentinel-master`（25382）、`redis-sentinel-replica`（25383）、`redis-sentinel-1` 至 `-3`（25384-25386），共享 `redis-sentinel-net` 的 network namespace | Redis、Cache、Security 的 sentinel 轮次，主节点名 `kxed`，sentinel 报告 `127.0.0.1:<端口>` |
| `docker compose --profile tidb up -d` | `tidb`（25400）、一次性的 `tidb-init` | TiDB 轮次，`tidb-init` 建好测试库后退出 |
| `docker compose --profile search up -d` | `meili`（25700）、`typesense`（25108）、`clickhouse`（25123）、`elasticsearch`（25920）、`opensearch`（25921） | 外部检索引擎，占内存较多；`search-engines` 轮次开跑前自己用 `docker compose --profile search up --detach --wait` 拉起这五个服务并等健康检查通过，轮次结束不停止，不再需要时用 `docker compose --profile search stop meili typesense clickhouse elasticsearch opensearch` 停掉 |
| `docker compose --profile storage up -d --wait rustfs` 后 `docker compose --profile storage run --rm rustfs-init` | `rustfs`（25900），S3 兼容对象存储 | `upload-s3` 轮次；`rustfs-init` 建 bucket `kxed-test`，密钥取 `.env` 的 `KXED_SERVICES_S3_SECRET_KEY` |
| `docker compose --profile tools build netfilter valkey-faketime redis-faketime postgres-faketime mysql-faketime tidb-faketime` | 只构建镜像，定义在 `compose.tools.yaml`，由 `compose.yaml` 经 include 引入 | `netfilter` 是黑洞用例与 `cargo xtask db-outage` 需要的 iptables 镜像；前四个 faketime 镜像是同版本的 Valkey、Redis、PostgreSQL、MySQL 加 libfaketime；tidb-server 是静态链接的 Go 程序，libfaketime 无效，`tidb-faketime` 镜像改掉 vDSO 符号名让 Go 回退到系统调用，再由启动器用 seccomp user notification 给 `CLOCK_REALTIME` 加偏移（机制见 [STORAGE.md](capabilities/task/STORAGE.md)）。用例自己起停容器，运行中改 `/var/lib/faketime/offset` 跳变服务器墙钟，monotonic 时钟不受影响；镜像只在缺失时自动构建，改了 `compose.tools.yaml` 里的定义要手工重建 |

PostgreSQL、MySQL 与 TiDB 按用途分库：`kxed_task_test`（Task 与 Fly，Fly 只认这个库名）、`kxed_search_test`、`kxed_seaorm_test`、`kxed_auth_test`、`kxed_plugin_stack_test`、`kxed_bench`，各轮次可以并行。PostgreSQL 与 MySQL 的建库脚本只在数据卷首次初始化时执行，需要新库时先 `docker compose rm -sf pg` 再 `docker volume rm kxed-test_pg-data`（MySQL 同理），然后重新 `up`。

测试变量由 `cargo xtask services env` 从 `.env` 生成，输出 `export K='V'` 行。`--sql <pg|mysql|tidb>`（默认 `pg`）决定全部 SQL 测试变量，`--kv <redis|valkey>`（默认 `redis`）决定 `KXED_TEST_TASK_REDIS_URL`、`_CONTAINER` 与 `KXED_TEST_CACHE_REDIS_URL`，`KXED_TEST_REDIS_URL` 在 `redis` 下连共享的 `redis`（25379）、在 `valkey` 下连 `task-valkey`，`--bench <pg|mysql|redis|valkey>` 额外输出 `KXED_BENCH_TASK_DATABASE_URL`；检索引擎、session、netfilter 镜像、faketime 镜像与 `benchmark/` 的 `KXED_BENCH_SURFACES_*`、`KXED_BENCH_SATURATE_REDIS_URL` 与连 `kxed_bench` 库的 `KXED_BENCH_SATURATE_TASK_PG_URL` 每次都输出。只在子 shell 里使用，不要与 `cargo xtask gate` 共用同一个 shell：设置了 `KXED_TEST_TASK_DATABASE_URL` 后，gate 的 nextest 步会改连真实库。

真实库轮次的唯一来源是 `cargo xtask services rounds`，它为每一轮自己生成同一组变量再运行测试，不需要先 `eval`：

```bash
cargo xtask services rounds --sql pg
cargo xtask services rounds --sql mysql --kv valkey
cargo xtask services rounds --only search-engines
cargo xtask services rounds --affected <rev> --list
cargo xtask services rounds --list
```

`services rounds` 开跑前用 `docker image inspect` 核对本轮所需的本地镜像：`task-kv` 需要 `kxed-test-netfilter:local` 与同种服务器的 faketime 镜像（redis 是 `kxed-test-redis-faketime:local`，valkey 是 `kxed-test-valkey-faketime:local`），`security-shared` 的 pg 目标需要 `kxed-test-redis-faketime:local`、valkey 目标需要 `kxed-test-valkey-faketime:local`，`task-sql-blackhole`、`auth-sql-blackhole`、`resident-sql` 与 `redis` 需要 `kxed-test-netfilter:local`，`task-sql-clock` 按后端需要 `kxed-test-postgres-faketime:local`、`kxed-test-mysql-faketime:local` 或 `kxed-test-tidb-faketime:local`，pg 的 `task-sql`、`auth` 与 `fly` 用这个镜像起 `pg-clusters` 的两台集群，同样需要 `kxed-test-postgres-faketime:local`；缺的镜像用 `docker compose --profile tools build <服务>` 自动构建。

随后为每个镜像建一个停止状态的占位容器 `kxed-test-image-hold-<服务>`（`docker create --name kxed-test-image-hold-<服务> <镜像> true`），已有占位指向同一镜像 ID 时保留，镜像重建过就换新占位。用例只用 `docker run --rm` 临时引用这些镜像，没有占位容器时本机任何 `docker image prune -a` 都会在轮次中途删掉它们；占位容器不运行、不占端口，不再需要时用 `docker rm kxed-test-image-hold-netfilter kxed-test-image-hold-valkey-faketime kxed-test-image-hold-redis-faketime kxed-test-image-hold-postgres-faketime kxed-test-image-hold-mysql-faketime kxed-test-image-hold-tidb-faketime` 清理，或一次删掉全部：`docker ps -aq --filter name=kxed-test-image-hold- | xargs docker rm`。

`db-outage` 设置了 `KXED_DB_OUTAGE_NETFILTER_IMAGE` 时同样预检该镜像，缺失时列出构建命令后失败。黑洞、迟到写入、回复配对与墙钟前跳用例缺镜像变量时直接失败，不打印 UNKNOWN 后通过。

`--sql` 选择全部按 SQL 后端运行的轮次，`--kv` 选 `task-kv`、`cache` 与 `event-durable`，`--kv valkey` 另选 `redis` 与 `security-shared`，`--s3 rustfs` 选 `upload-s3`，`--only <round>` 只跑一轮（没给后端时用该轮的第一个后端）；`search-engines`、`redis-cluster` 与 `redis-sentinel` 手工只能用 `--only` 选择，`verify-all` 的 `rounds` 阶段总是运行它们，在给定的后端里它们参与的每一个上各跑一次，一个都不参与时用第一个后端。每轮打印 `PASS|FAIL <轮次> <后端> <秒>`，最后汇总，有失败时非零退出。

`--affected <rev>` 按 `git diff --name-only <rev>`（含未提交改动）与未跟踪文件选出受影响的轮次再运行，加 `--list` 时只打印每轮及触发它的第一个路径。每轮的触发路径前缀登记在 `tools/xtask/src/services/affected.rs` 的 `TRIGGERS`，`Cargo.lock`、根 `Cargo.toml`、`crates/core/`、`crates/macros/`、`compose*.yaml` 与轮次命令本身触发全部轮次，Markdown 不触发。后端沿用 `--sql`、`--kv`、`--s3`，没给时每轮用第一个后端；选中的后端都不适用的轮次打印为 `not selected`。收口时 `<rev>` 取上一份收口记录的代码身份，收口记录的「未运行」表对照 `cargo xtask services rounds --list` 逐轮列出：受影响而没有运行的轮次记 UNKNOWN，不受影响的记 SKIP，各写理由，不合并成「其余轮次」。

手工调试单个用例时仍可在子 shell 里 `eval "$(cargo xtask services env ...)"` 后直接运行下表的命令。

| 轮次 | 后端 | 命令 |
|---|---|---|
| `task-sql` | pg、mysql、tidb | `cargo nextest run --profile sql --locked -p kxed-task --all-features --run-ignored all --lib --test storage_sql -E '(<基础筛选>) & !(<本后端排除项>)'`，基础筛选是 `(binary(storage_sql) & !test(/^paused::/) & !test(/^server_clock::/) & !test(/^faults::blackholed::/) & !test(=process::worker::worker_entry)) \| (kind(lib) & test(/^storage::sql::transaction::tests::/))`，排除项见下表；pg 上先 `docker compose --profile pg-clusters up --detach --wait --force-recreate --renew-anon-volumes pg-cluster-a pg-cluster-b` 重建两台刚 initdb 的集群（25435 与 25436，库 `kxed_cross_cluster`，变量 `KXED_TEST_PG_CLUSTER_A_URL` 与 `KXED_TEST_PG_CLUSTER_B_URL`，轮次结束停掉），`cross_cluster::` 用例证明另一集群上同名、同表 OID 的库按别的库拒绝；手工重跑前同样先重建这一对 |
| `task-sql-pause` | pg、mysql、tidb | `cargo test --locked -p kxed-task --all-features --test storage_sql paused:: -- --include-ignored`；它会 `docker pause` 数据库容器，单独成轮串行运行 |
| `task-sql-clock` | pg、mysql、tidb | `cargo nextest run --profile sql --locked -p kxed-task --all-features --run-ignored all --test storage_sql -E 'binary(storage_sql) & test(/^server_clock::<postgres\|mysql\|tidb>::/)'`；用例按引擎自起 faketime 库容器，在运行中跳变服务器墙钟，不读轮次的共享库 |
| `task-sql-blackhole` | pg、mysql、tidb | 同上的 nextest 命令，筛选 `binary(storage_sql) & test(/^faults::blackholed::/)`；用例按轮次库容器的镜像自起专用库再加 iptables 黑洞，证明连接回池时探测失败的连接被丢弃，以及空闲连接回收与关池的优雅关闭不等服务端回包；后两条在 MySQL 上断言连接走 TLS，是 sqlx-core TLS 补丁的回归用例（见 [third_party](third_party/README.md#sqlx-core-090)） |
| `resident-sql` | pg、mysql、tidb | `cargo test --locked -p kxed-example-resident-sql -- --ignored --test-threads=1`；用例按轮次库容器的镜像自起专用库，分别执行 docker stop/start、pause/unpause 和 iptables 黑洞，证明 Resident 调用有界返回文档化的 503 或 504、不重启即恢复、恢复后 fence 严格上升、带旧 fence 的写入被 CAS 拒绝 |
| `seaorm` | pg、mysql、tidb | pg 为 `cargo test --locked -p kxed-plugin-seaorm --features postgres,migration,testing --lib --test audit --test tenant -- --ignored --skip migration_process::holder_entry`；tidb 为 `cargo test --locked -p kxed-plugin-seaorm --no-default-features --features mysql,migration,testing --lib --test audit --test tenant -- --ignored --skip migration_process::holder_entry`，关掉默认的 `postgres` feature，否则 PostgreSQL 专属用例会拿 MySQL URL 运行；mysql 的命令是 tidb 的命令另加 `--test proxy_topology`，这个用例按 `KXED_TEST_TASK_DATABASE_CONTAINER` 的镜像另起两台 MySQL，经按连接轮转的进程内 TCP 代理连接，证明 `SeaOrmPlugin::new()` 照常启动而事务按落点随机通不过 `same_table`，`from_connection` 落到不同节点时报 `are not the same database`；`holder_entry` 是 `migration_process` 用例拉起的持锁子进程入口，缺变量时失败，所以轮次跳过它，父用例证明持锁进程被 SIGKILL 后下一个进程在 `lock.wait` 内取得锁、被 SIGSTOP 时等锁进程到期报错；含语句期限用例、FencedTable 的 claim、commit 计数用例与 `migrate_serialized` 的并发迁移用例、`TestDatabase` 的隔离与删除、独立库上的 keyset 翻页与 `migrate fresh`、`#[tenant]` 实体的租户作用域（重建 `kxed_tenant_*` 三张表）；URL 的用户要有建库权限 |
| `seaorm-replica` | pg | 先 `docker compose --profile replica up --detach --wait --force-recreate --renew-anon-volumes pg-primary pg-replica` 建一对流复制主从（25433 与 25434，库 `kxed_replica_test`），再 `cargo test --locked -p kxed-plugin-seaorm --features postgres --test read_replica -- --ignored`，证明 `ctx.read_db()` 读副本、同一请求写过主库后读主库；轮次结束停掉这对容器 |
| `auth` | pg、mysql、tidb | `cargo test --locked -p kxed-plugin-auth --all-features --lib -- --ignored`，mysql 与 tidb 另加 `--skip postgres_`；共享库合同含同一服务器另一个库上的 `delete_user_within` 与 `delete_current_within` 拒绝（用户要有建库权限），pg 上同 `task-sql` 先重建 `pg-clusters` 的两台集群，`postgres_` 用例在同名、同表 OID 的库上证明只靠 `system_identifier` 也按别的库拒绝 |
| `auth-sql-pause` | pg、mysql、tidb | `cargo test --locked -p kxed-plugin-auth --all-features --test outage_sql paused:: -- --ignored`；用例按轮次库容器的镜像自起专用库，`docker pause` 期间认证、签发、撤销与健康检查在 `operation_timeout`（1s）封顶内以 `Unavailable` 失败，已撤销的 token 不放行，unpause 后不重开连接池即恢复 |
| `auth-sql-blackhole` | pg、mysql、tidb | 同上命令，筛选 `blackholed::`；在专用库容器的网络命名空间里用 iptables DROP 服务端口，判据同 `auth-sql-pause`。另一条用例把库容器再接到一个专用网络上，两个 `AuthSessions` 实例各经一个地址连接，只 DROP 发往其中一个地址的包：被隔离的实例认证以 `Unavailable` 失败，另一实例在此期间撤销的 token 在分区解除后仍被它拒绝 |
| `fly` | pg、mysql、tidb | `cargo test --locked -p kxed-livecell-fly --all-features --lib seaorm::tests:: -- --ignored`，mysql 与 tidb 另加 `--skip postgres_`；另一个库与另一个集群上的 `delete_user_within` 拒绝同 `auth` |
| `search-db` | pg、mysql、tidb | `cargo test --locked -p kxed-plugin-search --test integration shared_database_contract -- --ignored`；mysql 另跑 `database::tidb_fts::tests::full_text_hits_rank_and_bind_through_fts_match_word`，tidb 另跑 `database::tidb_fts::tests::tidb_without_full_text_falls_back_to_like`，均为 `cargo test --locked -p kxed-plugin-search --all-features --lib <用例> -- --ignored --exact` |
| `search-sync` | pg、mysql、tidb | `cargo test --locked -p kxed-plugin-search --test integration shared_database_sync -- --ignored`，tidb 另加 `--skip shared_database_sync_triggers`（不支持触发器）；`sync_processes` 的 kill_stop 与 partition 场景分别自建并删除 `kxed_search_proc` 与 `kxed_search_part` schema 或库，outage 场景另起一个专用数据库容器并在结束时删除，可与其他轮次并发，测试账户需要建 schema 或建库的权限 |
| `notify` | pg、mysql、tidb | `cargo test --locked -p kxed-plugin-notify --test integration shared_database_contract -- --ignored`，变量 `KXED_TEST_NOTIFY_DATABASE_URL`，与 Task 测试库共用；用例只回滚与重建通知的三张表，迁移记录写独立的 `kxed_notify_test_migrations` 表 |
| `features` | pg、mysql、tidb | `cargo test --locked -p kxed-plugin-features --test integration shared_database_contract -- --ignored`，变量 `KXED_TEST_FEATURES_DATABASE_URL`，与 Task 测试库共用；用例先回滚再执行功能开关的迁移，覆盖本方言的 upsert、按字节比较的 scope 与两个服务进程收敛到同一结论 |
| `settings` | pg、mysql、tidb | `cargo test --locked -p kxed-plugin-settings --test integration shared_database_contract -- --ignored`，变量 `KXED_TEST_SETTINGS_DATABASE_URL`，与 Task 测试库共用；用例先回滚再执行设置表的迁移，覆盖本方言首次保存撞主键与条件更新影响 0 行时的 409 `settings_version_conflict`，以及两个服务进程按 `settings.refresh_interval` 重读后收敛到同一版本 |
| `session-sql` | pg、mysql、tidb | pg 为 `cargo test --locked -p kxed-plugin-session --features storage-postgres --test sql_shared -- --ignored`，mysql 与 tidb 换成 `--features storage-mysql`；只开所测后端的 feature，变量 `KXED_TEST_SESSION_DATABASE_URL`，两个独立的 store 实例共用一张表；同一命令还跑 `SessionPlugin::new()` 加 `session.backend = "database"` 的两个集群节点经 cookie 共享 session 的用例 |
| `session` | 跟随 `--sql pg` | `cargo test --locked -p kxed-plugin-session --features storage-redis -- --ignored --skip cluster::`；`cluster::` 是 `tests/topology/` 的 Redis Cluster 用例，由 `redis-cluster` 轮次运行 |
| `redis` | 跟随 `--sql pg`、`--kv valkey` | 先用 `docker compose --profile task up --detach --wait task-redis task-valkey` 拉起专用实例，再 `cargo test --locked -p kxed-plugin-redis --all-features --test real_server -- --ignored --skip blackholed_connections_to_a_real_server_are_replaced_and_readiness_recovers`，变量 `KXED_TEST_REDIS_URL`；最后同一命令换成 `--exact blackholed_connections_to_a_real_server_are_replaced_and_readiness_recovers` 单独跑黑洞用例：它在 `KXED_TEST_TASK_REDIS_CONTAINER`（pg 为 `task-redis`，valkey 为 `task-valkey`）的网络命名空间里用 `kxed-test-netfilter:local` 丢弃发往服务端口的全部包，valkey 目标下其余用例也连这个容器，所以不与它们同时运行；它证明 unresponsive 检查换掉全部业务连接、规则解除后 readiness 不重启即恢复 |
| `security-shared` | 跟随 `--sql pg`、`--kv valkey` | valkey 先用 `docker compose --profile task up --detach --wait task-redis task-valkey` 拉起 `task-valkey`，再 `cargo test --locked -p kxed-plugin-security --features storage-redis --lib -- --ignored shared processes_share_one_handler_counter_in_redis`，两个独立启动的 plugin 实例扣同一个 Redis 限流计数，handler 内 `RateLimiter` 同样共用一个计数，其 peek、hit、clear 在 Redis 上与进程内结论一致，Redis 卡住超过 `backend_timeout` 时 HTTP 层与 handler 内都拒绝、恢复后不重启即放行，计数 key 上的非数字值按空 key 计数并覆盖写回（`tests::rate_backend::shared::*`），变量 `KXED_TEST_REDIS_URL`；`shared::clock::` 另按 `KXED_TEST_REDIS_URL` 的 scheme 自起同种服务器的 faketime 容器（pg 目标用 `KXED_TEST_REDIS_FAKETIME_IMAGE`，valkey 目标用 `KXED_TEST_VALKEY_FAKETIME_IMAGE`），墙钟前跳不锁 key、后跳最多锁一个发放间隔 |
| `plugin-stack` | 跟随 `--sql pg` | `cargo test --locked -p kxed-example-plugin-stack --test integration notes_schema -- --include-ignored` |
| `task-kv` | redis、valkey | 先 `docker compose --profile task up --detach --wait --force-recreate --renew-anon-volumes task-redis task-valkey` 重建专用实例，再分两批运行 `cargo test --locked -p kxed-task --features storage-redis --test storage_redis -- --include-ignored --test-threads=1 --skip process::worker_entry`：第一批在末尾追加 `--skip paused:: --skip reply_pairing:: --skip blackhole:: --skip late_writes:: --skip persistence::`，第二批追加筛选 `paused:: reply_pairing:: blackhole:: late_writes:: persistence::`，只跑暂停、杀掉、重启或黑洞专用容器的用例，整套串行一条命令在负载下会接近 10 分钟；`worker_entry` 是父进程用例拉起的子进程入口，缺变量时失败，所以轮次跳过它；之后运行 `cargo test --locked -p kxed-smoke --features task-redis --test cli control::redis_ -- --ignored --test-threads=1`，两个服务进程与命令进程共用专用实例上的 Task 存储，验证维护状态与队列暂停由一处写下、两边都跟上 |
| `upload-s3` | rustfs | 先启动 `storage` profile 的 `rustfs` 并运行 `rustfs-init`，再 `cargo test --locked -p kxed-plugin-object-store --features multipart --test s3 -- --ignored` 与 `cargo test --locked -p kxed-plugin-livecell --features object-store --test upload_s3 -- --ignored`；需要 `.env` 的 `KXED_SERVICES_S3_SECRET_KEY` |
| `cache` | redis、valkey | 先用 `docker compose --profile task up --detach --wait task-redis task-valkey` 拉起 `task-kv` 的专用实例（已在运行时不重建），再运行 `cargo nextest run --locked -p kxed --all-features --run-ignored only --test integration -E 'test(/^webhook_replay::/)'`（`Cache::once` 的 Redis 变体），再运行 `cargo test --locked -p kxed --all-features --test cli_exclusive_redis -- --ignored --test-threads=1`（两个命令进程经 Redis 互斥，含持锁进程被 SIGKILL 后锁留到 ttl），再运行 `cargo test --locked -p kxed-plugin-cache --features storage-redis --lib --test redis -- --include-ignored --test-threads=1`，变量 `KXED_TEST_CACHE_REDIS_URL`；`--lib` 带上 lib 里「有连接池时只有显式 `redis` 选中共享 cache」的用例；integration 用例各用自己的 `cache.redis.prefix` |
| `event-durable` | pg、mysql、tidb、redis、valkey | SQL 后端运行 `cargo nextest run --locked -p kxed --all-features --run-ignored only --test integration -E 'test(/^durable_event::backends::sql::/) & !test(/::outage_/)'`，再单独运行 `-E 'test(/^durable_event::backends::sql::outage_/)'`（停掉 `KXED_TEST_TASK_DATABASE_CONTAINER` 再启动）；KV 后端先 `docker compose --profile task up --detach --wait task-redis task-valkey`，再分两步运行 `backends::redis::` 的非中断用例与 `outage_` 用例（停掉 `KXED_TEST_TASK_REDIS_CONTAINER`）。变量 `KXED_TEST_TASK_DATABASE_URL` 或 `KXED_TEST_TASK_REDIS_URL`，每个用例用独立的 `tasks.storage.namespace`，SQL 业务表名与 namespace 相同、用完删除；用例每进程只能设置一次日志，所以用 nextest 而不是 `cargo test`；轮次结束后 teardown 对本轮的存储容器执行 `docker start`，用例被超时杀掉时容器也不会一直停着 |
| `redis-cluster` | 手工只能 `--only` 选择 | 先按上表重建 `redis-cluster` profile 并运行 `redis-cluster-init`，再 `cargo test --locked -p kxed-plugin-redis --all-features --test topology -- --ignored --test-threads=1 --nocapture cluster::`，再 `cargo test --locked -p kxed-plugin-cache --features storage-redis,kxed-plugin-redis/sentinel --test topology -- --ignored --test-threads=1 --nocapture cluster::` 与 `cargo test --locked -p kxed-plugin-security --features storage-redis,kxed-plugin-redis/sentinel --test topology -- --ignored --test-threads=1 --nocapture cluster::`，覆盖 Cache 与 Security 限流在每个主节点上的共享计数、主节点故障切换与网络分区，最后 `cargo test --locked -p kxed-plugin-session --features storage-redis --test topology -- --ignored --test-threads=1 --nocapture cluster::` 覆盖 Redis Cluster 上的 session 读写、过期、撤销、`session stat` 跨主节点计数与主节点故障切换，变量 `KXED_TEST_REDIS_CLUSTER_URL` 与 `KXED_TEST_REDIS_CLUSTER_CONTAINER_PREFIX`；故障转移用例会 `docker kill` 一个主节点再 `docker start` 它，输出恢复耗时；分区用例把 `<前缀>net` 容器 `docker network disconnect` 出 compose 网络再连回，测试进程与整个拓扑断开，节点之间照常互通 |
| `redis-sentinel` | 手工只能 `--only` 选择 | 先按上表重建 `redis-sentinel` profile，再运行 redis、cache 与 security 三条命令，过滤器换成 `sentinel::`，变量 `KXED_TEST_REDIS_SENTINEL_URL` 与 `KXED_TEST_REDIS_SENTINEL_CONTAINER_PREFIX`；故障转移用例等三个 sentinel 都报告新主节点后才 `docker start` 旧主节点，再等 sentinel 把它改配为新主节点的副本，超时时带出每个 sentinel 的 `SENTINEL MASTER` 与 `INFO sentinel` |
| `search-engines` | pg、mysql、tidb，手工只能 `--only` 选择 | 先用 `docker compose --profile search up --detach --wait meili typesense clickhouse elasticsearch opensearch` 拉起五个引擎（已在运行时不重建），再运行用例：pg 为 `cargo test --locked -p kxed-plugin-search --features elasticsearch,opensearch,clickhouse,meilisearch,typesense --test integration -- --include-ignored --skip shared_database_contract --skip shared_database_sync --skip sync_processes::relay_entry`；mysql 与 tidb 只跑读 SQL 变量的 `sync_processes`：同一命令在 `--test integration` 之后接 `sync_processes:: -- --include-ignored --skip sync_processes::relay_entry`。`relay_entry` 是 `sync_processes` 用例拉起的子进程入口，缺变量时失败，所以轮次跳过它；`sync_processes` 还包含 relay 与业务库或引擎分区（测试进程内 TCP 转发注入）和业务库 docker stop、pause 两个场景，后者按 `KXED_TEST_TASK_DATABASE_CONTAINER` 所指容器的镜像另起专用库容器。`engine_outage` 按五个共享引擎容器的镜像、环境与命令各起一个专用容器，依次 docker stop、pause，证明查询与写入在客户端期限内返回 `Unavailable`、恢复后同一个引擎实例照常读写。两组都需要本机 docker |
| benchmark 本机诊断 | `services env --bench <pg\|mysql\|redis\|valkey>` | 见 [benchmark README](benchmark/README.md)；正式验收仍按 AWS 参考环境 |

`task-sql` 的基础筛选另外排除 `paused::`、`server_clock::` 与 `faults::blackholed::` 三组，它们只在各自的轮次运行。`task-sql` 用 nextest 并发运行 `storage_sql` 与 lib 里读 `KXED_TEST_TASK_DATABASE_URL` 的 `storage::sql::transaction::tests` 用例；行锁、会话上限、连接池、并发建索引等用例标为 ignored，只在这一轮由 `--run-ignored all` 运行，gate 里计为 ignored。变量缺失时这些用例直接失败，不打印 SKIP 后通过。

只适用于部分后端的用例在其他后端上 panic，`services rounds` 按 `--sql` 把它们排除在本轮之外，正常轮次的清单里不出现它们：

| 后端 | 排除的用例 |
|---|---|
| pg | 名称含 `::sqlite_` 的 SQLite 专属用例；名称含 `::mysql_` 的 MySQL 协议专属用例 |
| mysql | SQLite 专属用例；`concurrent_index::*` 与名称含 `::postgres_` 的 PostgreSQL 专属用例；只在 SQLite 与 PostgreSQL 上成立的 `activation::owned_and_injected_stores_start_when_the_health_scan_outlasts_the_control_timeout`；逐项提交专属的 `storage::sql::transaction::tests::admission::an_admission_abandoned_inside_its_transaction_returns_the_admission_permit` 与 `storage::sql::transaction::tests::settlement::an_abandoned_finish_frees_its_connection_after_one_continuation_and_one_release_probe`（MySQL 的接纳与结算走 group commit，不经接纳许可与放弃续跑） |
| tidb | SQLite 专属用例；mysql 一行里的 `concurrent_index::*`、`::postgres_` 用例与那条 activation 用例；`storage::sql::transaction::tests::statements_outside_transactions_carry_session_wait_limits`（TiDB 用自己的会话变量限制等待）。TiDB 逐项提交，运行 mysql 排除的两个逐项提交用例 |

SQLite 专属用例在 gate 的 SQLite 运行里覆盖。新增只在一种后端上成立的用例时，名字以后端名开头（`sqlite_`、`postgres_`、`mysql_`），轮次按前缀排除；在两种以上后端成立的用例按全名加进 `tools/xtask/src/services/commands.rs` 的排除常量，由同文件的 `task_sql_filter` 按后端组合；`tools/xtask/src/services/rounds/mod.rs` 只维护轮次清单与后端。其余 lib 用例不读这个变量，结果与 gate 的 SQLite 运行相同，不再重复。nextest 每个用例一个进程，`storage_sql` 进程内的 `DATABASE_SLOTS` 不再跨用例生效，同库并发由 `.config/nextest.toml` 中 `sql` profile 的 `task-sql` 测试组限制，gate 的 SQLite 运行不受此限。各进程同时首次建表是安全的：PostgreSQL 在迁移事务里取 advisory lock，MySQL 与 TiDB 用 `CREATE TABLE IF NOT EXISTS` 内联索引并在补列、补索引失败后复查目录，SQLite 每个用例用自己的临时文件。

`cargo xtask db-outage` 与 `disk-full` 自己创建并删除 `kxed-c4-*` 容器，`k8s-rolling` 自建 kind 集群，都不使用这里的服务。Lake 测试默认用本地 stub，真实 Lake 指向云服务。

## 部署和性能验证

Docker 或部署资产变化还要构建真实 image，并运行受影响 topology 的协议与退出测试：

```bash
docker build -f examples/full-backend/Dockerfile \
  --build-arg KXED_REVISION="$(git rev-parse HEAD)" \
  --build-arg KXED_VERSION="$(cargo metadata --locked --no-deps --format-version 1 | jq -r '.packages[] | select(.name == "kxed") | .version')" \
  -t kxed-full-backend:local .
tests/deploy/container-smoke.sh
tests/deploy/ec2-proxy-smoke.sh
deploy/compose/smoke.sh n1
```

部署镜像的 `/healthz`、`/readyz`、`/metrics` 只在 management 端口 9090 应答：`deploy/compose/smoke.sh` 的 `n1` 与 `split` 给协议检查传 `--management-port`，`tests/deploy/ec2-proxy-smoke.sh` 全部经 9090 读 readiness。Compose 还可选择 `nginx`、`caddy`、`split` 或 `full-stack`。Gateway API schema 使用固定 v1.6.1 standard CRD；真实 Gateway runtime、Ingress、EC2 proxy 和 N=1 rollback 按对应部署 README 复现。

性能或 Fabric hot path 变化必须运行 release 门禁并保留原始输出，覆盖范围与成功标记见 [性能与容量验收第 5 节](docs/BENCH.md#5-可重复运行命令)，命令见 [benchmark README 的运行一节](benchmark/README.md#运行)。

Resident 放置、租约、接管门控或 fence 变化必须包含 `kxed-resident-orchestrator`：它是唯一用 3 个真实进程覆盖 SIGSTOP 接管、SIGCONT 残留回收、SIGKILL 接管与 fence 单调的门禁，并在 `KXED__FABRIC__PSK` 下运行。

验收阈值由 [性能与容量验收](docs/BENCH.md) 维护。实际结果写入 [验收记录](docs/verification/README.md)，绑定 revision、工作树、机器、命令和原始输出。debug 数字、历史 artifact 或单对 socket benchmark 不能替代完整门禁。

## Pull request 证据

Pull request 描述按 `.github/pull_request_template.md` 的三节填写：

| 小节 | 内容 |
|---|---|
| Behavior | 用户可见的行为、对应规格与失败语义，破坏性变化附 UPGRADING 小节链接 |
| 受影响合同 | 同步改动的 SPEC、DESIGN、配置、教程、示例与部署资产，以及移动后的链接、锚点与 `.stdai/standards/` reference |
| Evidence | `cargo xtask gate` 在最终 commit 上的各步结果，步骤名与 `cargo xtask gate --list` 一致；改动真实库、部署、Resident 或性能时加对应的 `services rounds`、`release`、`kxed-resident-orchestrator` 或 bench-gate 结果，留档的运行写进 `docs/verification/` |

未执行或缺少运行环境的项目标为 `UNKNOWN`，并写明缺的条件。部分门禁失败时分别报告相关 `PASS` 与无关 `FAIL`，不能把整组描述成全绿。历史记录只证明它记录的 revision，不能代替本次运行。
