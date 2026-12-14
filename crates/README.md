# 按用途找 crate

写业务应用从 [kxed](kxed/README.md) 开始。写独立插件先看 [kxed-core](core/README.md) 的生命周期。下表覆盖本目录的所有一级包。

| 用途 | 包 |
| --- | --- |
| 应用入口、协议和命令 | [kxed](kxed/README.md) · [系统服务](cli-ops/README.md) |
| 配置、上下文与插件接口 | [core](core/README.md) · [过程宏](macros/README.md) |
| 后台任务、事件、实时推送和集群 | [runtime](runtime/README.md) |
| 数据库、登录、缓存等可选能力 | [plugins](plugins/README.md) · [插件清单](plugins/docs/README.md) |
| 页面、组件与管理后台 | [livecell](livecell/README.md) · [站点元数据](web-site/README.md) |
| 生成 HTML，处理视图更新 | [view](view/README.md) · [view-core](view-core/README.md) · [view-macros](view-macros/README.md) |
| 复式记账和表格处理 | [ledger](ledger/README.md) · [spreadsheet](spreadsheet/README.md) |
| 时间格式、翻译及通用工具 | [duration](duration/README.md) · [i18n](i18n/README.md) · [utils](utils/README.md) |
| 启动真实进程做验证 | [smoke](smoke/README.md) |

[依赖方向](../docs/maintainers/LAYOUT.md) · [发布顺序](../docs/maintainers/RELEASING.md#打包依赖顺序)
