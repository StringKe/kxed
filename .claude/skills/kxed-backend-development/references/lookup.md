# 找不到时怎么查

## 定位锁定版本

下游仓库按 `Cargo.lock` 锁定 kxed。读别的版本会得到编译不过的名字。

```bash
rg -A2 '^name = "kxed"$' Cargo.lock
ls -d "${CARGO_HOME:-$HOME/.cargo}"/git/checkouts/kxed-*/<提交号前 7 位>
```

第一条命令的 `source` 行末尾 `#` 之后是提交号。第二条没有输出时，依赖还没拉到本机，先让能跑构建的人拉依赖，不改读别处的检出。

## 读哪些目录

按这个顺序。前一层找到了就不往下。

| 目录 | 内容 |
| --- | --- |
| `docs/reference/` | `INTENT-INDEX.md` 是最短的对照表，`CAPABILITY-MAP.md` 按任务找能力，`CAPABILITIES.md` 找 feature，`GLOSSARY.md` 按术语找类型，`SPEC.md` 列全部公开名字 |
| `crates/plugins/docs/` | 插件手册：数据库、缓存、HTTP、对象存储、邮件、Mesh、事件等。先看 `README.md` |
| `crates/runtime/docs/` | 任务、定时、事件、有状态对象 |
| `crates/core/docs/`、`crates/utils/README.md` | 插件生命周期；ID、金额、时间、文本、网络、密码学小工具 |
| `docs/guide/` | 完整可运行教程 |
| `examples/` | 可直接编译的应用 |
| `crates/*/src/` | 手册没写时查源码 |

## 搜什么词

用业务意图的中文和框架的叫法搜手册，再搜源码。自己想好的实现词（`SET NX`、`for attempt`、`ipad`）通常搜不到。

```bash
rg -n -i '租约|续期|lease' <检出>/docs/reference <检出>/crates/*/docs
rg -n 'pub (async )?fn \w*(lease|renew|maintain)' <检出>/crates/*/src
```

- 找到底层接口（trait、store、trait 的单个方法）时，再往上找一层：搜谁在调用它。`SlotLeaseStore` 之上有 `SlotLeasePool::maintain_until_lost`，手写循环之上有 `CallRetry`。
- 手册表格里的「我要做什么」列比标题好搜。
- 编译器找不到类型时查 `crates/kxed/src/plugins/` 里有没有再导出、对应 feature 开没开。
- 编译通过但运行时取不到句柄时查插件有没有注册。
- 升级后名字变了查 `docs/how-to/UPGRADING.md`。

## 确认没有之后

1. 回馈给 kxed：说明业务场景、查过的手册和搜过的词、期望的接口形状、最小复现。由框架补能力。
2. 不在应用里写一份通用实现来顶替。任务等不及时，先问派单的人。
3. 对方同意临时自写时，代码集中在一个模块，注释写明缺的是哪项能力，框架补上后删掉。
4. 有但接口别扭或默认值容易错，同样回馈。
