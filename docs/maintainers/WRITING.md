# 文档写法与检查

先写读者要完成的事。标题可以是「按业务 ID 去重」或「配置加载顺序」。开头直接给结果或适用条件。

## 选择位置

| 文档 | 写什么 | 放在哪里 |
| --- | --- | --- |
| 项目首页 | 用途、最小工程、两次请求与结果 | [README](../../README.md) |
| 教程 | 一个能运行的工程，按顺序写文件、执行命令、核对输出 | [guide](../guide/README.md) |
| 操作指南 | 已有项目的前提、动作、成功信号和失败恢复 | [how-to](../how-to/README.md) 或对应部署目录 |
| 参考手册 | 输入、默认值、约束、返回值与错误 | [reference](../reference/README.md) 或对应包的 `docs/`，按下节的表选 |
| 原理 | 用一个场景解释为什么这样设计、代价和适用范围 | [concepts](../concepts/README.md) |
| 设计稿 | 还要改代码才能完成的方案，或跨端结构的说明 | [design](../design/README.md)。实施完后把仍然有效的规则并进手册，再删掉设计稿 |
| 示例 | 依赖、启动、验证和清理命令 | [examples](../../examples/README.md) 的项目目录 |
| 维护 | 改动范围、检查命令和失败处理 | [maintainers](README.md) |

每段只回答一个问题。步骤写成有序列表，字段或选项用表格。示例中的命令和结果分开放。跨页引用直接链接到目标标题。

把「框架提供完善的内置配置预检能力」改为「运行 `./app config check`。命令失败时，按报告中的键名修改配置，再次检查」。读者能据此继续操作。

每次新增页面，在所属索引加链接。删除标题时同步修改指向它的链接。

### 参考手册放哪个目录

看使用者怎样得到这个能力，不看代码写在哪个包里。

| 能力怎样启用 | 目录 | 例子 |
| --- | --- | --- |
| 有了 `App` 就能用，最多再开一个 Cargo 特性 | `docs/reference/` | HTTP、加密、上传、测试 |
| 要在 `App` 上注册官方插件，从 `kxed::plugins` 导入 | `crates/plugins/docs/` | 数据库、认证、账本 |
| 任务、事件、推送、有状态对象与节点通信 | `crates/runtime/docs/` | TASK、EVENT |
| 服务端页面、组件与管理后台 | `crates/livecell/docs/` | SDUI、FLY |
| 自己写插件 | `crates/core/docs/` | PLUGIN |

账本和电子表格的代码在独立的包里，使用者仍然从 `kxed::plugins` 导入，手册因此放在插件目录。其余包只写 `README.md`，说明这个包做什么、怎样单独依赖、手册在哪里。

包的 `docs/` 只放手册。教程、设计稿和维护流程放在仓库的 `docs/` 下，读者不用先猜它属于哪个包。源码目录 `src/` 里不放使用手册，那里的文档没有索引链接，代码示例也不受检查。给改代码的人看的说明写成模块注释。

### 文件怎么命名

- 目录的导航页叫 `README.md`，其他文档用大写短横线命名。教程用两位序号加小写主题，例如 `05-database.md`。
- 名字写出主题，单看文件名就知道内容。`TASK-STORAGE.md` 能看出是任务的存储，`STORAGE.md` 会和文件存储混淆。
- 新手册不要和其他目录里的手册重名，正文只写文件名时读者才找得到。插件手册与它支撑的底层手册主题相近时，在名字里写出差别，例如 `LIVECELL.md` 讲运行时，`LIVECELL-HOST.md` 讲怎样接进应用。
- 同一主题有多篇时用相同前缀，例如 `AUTH.md`、`AUTH-SETUP.md`、`AUTH-SYNC.md`。
- 名字里不写状态和版本。`REDESIGN`、`V2` 这类词在方案落地后就不再准确。

## 哪些改动要一起写

先列出本次改动会改变的操作和结果。读者可能只看到一份教程，或只在排错页搜索错误码。表中的每个入口都要核对，详细规则只在一个地方解释。

| 改动 | 需要核对的入口 | 验证信号 |
| --- | --- | --- |
| 新增特性或公开类型 | [主包特性](../../crates/kxed/Cargo.toml)、[能力表](../reference/CAPABILITIES.md)、[公开导出](../reference/SPEC.md#公开名字与-prelude)、[术语](../reference/GLOSSARY.md) | 使用主包提供的最小特性组合能导入类型 |
| 移除、合并或拆分特性 | 对比上个发布标签与当前主包清单，更新[升级指南](../how-to/UPGRADING.md#旧特性如何迁移)、[能力表](../reference/CAPABILITIES.md)和[变更记录](../../CHANGELOG.md) | 对照旧特性连带开启的依赖，在独立工程验证新组合能导入原来需要的类型。缺少其中一项时也要核对报错 |
| 新增插件、配置或命令 | [插件索引](../../crates/plugins/docs/README.md)、对应插件页、[配置参考](../reference/CONFIGURATION.md)、[命令表](../guide/04-commands.md#内建命令) | 说清编译、注册和配置三步。用应用帮助、预检和实际启动核对 |
| 修复超时、权限、去重或重连 | 受影响的教程、参考、[排错](../guide/troubleshooting.md)与[变更记录](../../CHANGELOG.md) | 用曾错误放行或错误重试的输入，核对返回值和最终数据 |
| 修改客户端接口、宿主命令或发布方式 | [客户端](../../clients/README.md)、[npm 接入](../how-to/NPM-PACKAGES.md)、相应 SDK 与示例 | 同时检查请求方、处理方和取消时的行为。对照包清单和实际工作流 |
| 修改部署默认值或进程角色 | [上线](../how-to/OPERATIONS.md)、[部署目录](../../deploy/README.md)、[恢复](../../deploy/RECOVERY.md) | 在实际角色下确认端口、就绪、任务领取、停机和恢复结果 |

### 检查主包特性是否都有入口

在仓库根目录用 Bash 或 Zsh 运行。命令只取[能力表](../reference/CAPABILITIES.md)的特性列，与 Cargo 元数据逐行比较。每个名称在特性列中只出现一次。即使正文提到同一个名字，也要在特性列登记。

```bash
(
  set -euo pipefail
  export LC_ALL=C
  declared=$(cargo metadata --locked --no-deps --format-version 1 |
    jq -er '.packages[] | select(.name=="kxed") | .features | keys[]' | sort)
  listed=$(awk -F '|' '/^\|/ && $3 ~ /^ *`/ { print $3 }' docs/reference/CAPABILITIES.md |
    rg -o '`[a-z0-9-]+`' | tr -d '`' | sort)
  diff -u <(printf '%s\n' "$declared") <(printf '%s\n' "$listed")
)
```

退出码为零且没有差异表示名称一致。减号开头的条目需要补入口，加号开头的条目需要检查拼写、重复或已删除的开关。组合开关的含义仍要对照主包清单。教程校验使用仓库源码，发布包是否能运行要另做[外部项目验证](../../CONTRIBUTING.md#readme-consumer)。

## 代码和输出

1. 教程按 `01-start.md` 的格式标出文件名，首段不超过两句、120 字，先给完整工程。每篇只设一个「验证」小节，包含可执行命令。接近 400 行时按任务拆篇。
2. 参考手册的 Rust 示例接入对应 crate 的 doctest。片段无法独立编译时，用 `rust,ignore`，紧邻上一行写 `<!-- 不编译：理由 -->`。示例不能用 rustdoc 隐藏行。
3. 行为有变化时同步更新参考、教程、示例和 [变更记录](../../CHANGELOG.md)。术语表补定义，完整规则只放在所属页面。

教程里的 Rust 和 TOML 代码块会读取上一行非空文字。要创建源文件，把「新建 `src/main.rs`」放在代码块前的最后一行正文。标记与代码之间可以有空行和 HTML 注释，插入新的说明段落会让运行器漏掉文件。只展示函数片段时，把 `request.text` 这类带点的字段名放进代码块，或在代码块前单独说明用途。解析器会把反引号中带字母扩展名的内容识别为文件路径。命令即使只选一章，也会先解析整套教程。

| 教程代码块标记 | `guide-check` 动作 |
|---|---|
| ```` ```bash run ```` | 按指定环境变量启动刚编译的教程二进制（同地址已有旧进程时先优雅关停） |
| ```` ```bash exec ```` | 执行验证 shell 命令（内置替代 `websocat`，`cargo run -- <cmd>` 自动替换为已构建二进制） |
| ```` ```text input ```` / ```` ```text output ```` | 向紧邻的 WebSocket 会话发送文本帧；逐行比对上一条 `exec` 的标准输出（`<n>` 匹配正整数） |
| `<!-- guide-check: stop 127.0.0.1:<port> -->` | 主动向监听该地址的教程进程发送 SIGTERM 并等待干净退出 |

## 验证

```bash
cargo xtask docs-check --strict-prose
cargo xtask guide-check
```

第一条检查相对路径、标题、配置、术语、重复段落等。第二条重建教程工程并比对输出。修改首页还要跑 [README consumer](../../CONTRIBUTING.md#readme-consumer)。

插件手册给出 `[dependencies]` 时，在[独立工程](../how-to/UPGRADING.md#在独立项目试用当前源码)里只启用示例列出的特性。首次解析后保留锁文件，逐例运行 `cargo check --locked`。多个示例一起构建或改用 `--all-features` 都可能让其他依赖补齐漏写的特性。只有局部代码时，写明调用位置、所需导入和要由应用实现的类型，验证结果里区分「依赖可解析」和「完整示例可编译」。

## 细节归属

框架默认值查[配置参考](../reference/CONFIGURATION.md)，插件默认值查[对应插件](../../crates/plugins/docs/README.md)。接口和错误查[产品规格](../reference/SPEC.md)，设计理由查[框架设计](../concepts/DESIGN.md)。实测值与验收标准分别放在[性能数据](PERFORMANCE.md)和[基准规范](../../benchmark/docs/BENCH.md)。

下表供 `docs-check` 查重。识别文本只出现在指定的主参考中，路径相对于本文。

| 细节 | 识别文本 | 主参考 |
| --- | --- | --- |
| 跨进程名字的缺省值 | `缺省取类型名或函数名`、`不带 crate 前缀` | `../reference/SPEC.md#712-跨进程名字与改名` |
| 配置预检的开启取值与退出码 | `EX_CONFIG`、`否则退出 78`、`以 78 退出`、`退出码 78` | `../reference/CONFIGURATION.md#配置预检` |
| Task 输入与结果上限 | `62,837`、`64,504` | `../../crates/runtime/docs/TASK.md#1-封闭类型和声明` |
| Resident 托管依赖 Task 执行面 | `residents.hosting.enabled requires tasks.execution.enabled` | `../reference/CONFIGURATION.md#推导默认值与键间约束` |
| Resident 单帧上限 | `65024` | `../../crates/runtime/docs/RESIDENT.md#2-声明` |
| 停机期限之和与部署退出窗口余量 | `共 22`、`仍留 8 秒`、`3 秒 Fabric` | `../reference/SPEC.md#13-生命周期` |
| section 归属判定 | `的闭包里读过它` | `../reference/CONFIGURATION.md#section-的归属` |
| WebSocket 连接上的身份复查与活动续期 | `按认证记录复查`、`只用 WebSocket 的客户端` | `../../crates/plugins/docs/AUTH.md#撤销与活动` |
| WebSocket 上每次身份检查的存储读取成本 | `两次认证存储读取` | `../../crates/plugins/docs/AUTH.md#撤销与活动` |
| 复查间隔内的检查方式 | `只查本地到期` | `../../crates/plugins/docs/AUTH.md#撤销与活动` |
| 运维命令各退出码的含义 | `存储或远程节点不可用`、`已回滚或停机` | `../reference/SPEC.md#2-应用依赖和入口` |
| browser-regression 的 `MORPH_RATIO` 逐批读数 | `首轮与走查修复后重跑各一次是`、`的完整 gate 一次是` | `../../benchmark/docs/BENCH.md#39-性能面` |
| 命令进程里被拒绝的调用与进程内后端的结局 | `命令进程没有任何连接`、`不在命令进程自己的状态上执行函数体`、`只作用于命令进程自己的副本` | `../reference/SPEC.md#21-命令进程` |

## 文档检查规则

规则位于 [docs_check](../../tools/xtask/src/docs_check/)。增加规则时，更新 `steps.rs` 或 `documents.rs`、`registry.rs` 和下表。

| 失败类型 | 源文件 |
| --- | --- |
| 链接、锚点与目录树 | `links.rs`、`slug.rs`、`layout.rs`、`doc_index.rs`、`table_columns.rs` |
| 节号与外部站点链接 | `section_refs.rs`、`site_links.rs`、`published_docs.rs` |
| 代码路径、特性与补丁 | `code_paths.rs`、`features.rs`、`patches.rs`、`patch_retirement.rs`、`licenses.rs` |
| 代理说明里的名字与手册路径，`ai docs` 命令打印的文档路径 | `guide_names.rs`、`cli_catalog.rs` |
| 代码示例、摘录与 curl | `snippets.rs`、`hidden_lines.rs`、`excerpts.rs`、`curl.rs`、`escape_hatch.rs` |
| 配置键与进程内数据面 | `cluster_keys.rs`、`config_keys.rs`、`config_defaults.rs`、`process_local.rs` |
| 指标、错误码、告警与工具 | `metrics.rs`、`codes.rs`、`sources.rs`、`alerts.rs`、`tools.rs`、`diagnostics.rs` |
| 公开导出、枚举与术语覆盖 | `non_exhaustive.rs`、`config_fields.rs`、`enum_tables.rs`、`prelude.rs`、`spec_modules.rs`、`glossary_coverage.rs` |
| 命令、打包、夹具与插件索引 | `command_names.rs`、`command_reserved.rs`、`releasing.rs`、`fixtures.rs`、`plugin_index.rs`、`round_commands.rs` |
| 旧名拦截与命名规范 | `removed_names.rs`、`code_identifiers.rs`、`naming_exceptions.rs`、`doc_names.rs`、`env_names.rs`、`config_names.rs`、`code_names.rs`、`metric_names.rs`、`command_verbs.rs` |
| 散文去重、归属、篇幅与规则表 | `repetition.rs`、`ownership.rs`、`paragraph_length.rs`、`guide_pages.rs`、`rule_globs.rs`、`rule_tables.rs` |
