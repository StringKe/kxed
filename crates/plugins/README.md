# kxed-plugins

业务应用通常从 `kxed` 主包选择特性并注册插件。打开[插件目录](docs/README.md)按任务查找入口、存储要求与示例。[plugin-stack](../../examples/plugin-stack/README.md)演示如何组合多个插件。

| 工作 | 手册 |
| --- | --- |
| 登录与权限 | [认证入口](docs/AUTH-SETUP.md) · [第三方登录](docs/OAUTH.md) · [OAuth 服务端](docs/OAUTH-PROVIDER.md) · [授权同步](docs/AUTH-SYNC.md) |
| 持久化与任务 | [数据库](docs/SEAORM.md) · [缓存](docs/CACHE.md) · [待发消息](docs/OUTBOX.md) · [Webhook](docs/WEBHOOK.md) |
| 客户端与服务调用 | [协议选择](docs/RPC.md) · [独立 JSON-RPC 监听](docs/RPC-JSONRPC.md#独立监听的严格-json-rpc-router) · [HTTP 客户端](docs/HTTP-CLIENT.md) |
| 页面与排障 | [Livecell](docs/LIVECELL-HOST.md) · [页面调试条](docs/DEBUG-BAR.md) · [请求记录](docs/INSPECT.md) |

## 独立宿主

直接依赖 `kxed-plugins` 时，默认不编译任何插件。下面启用 SQLite 与缓存。

```toml
[dependencies]
kxed-plugins = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = ["seaorm-sqlite", "cache"] }
```

从 `kxed_plugins::seaorm` 和 `kxed_plugins::cache` 导入插件。通过 [PluginManager](../core/docs/PLUGIN.md) 声明依赖并提供配置。这里选择的 `cache` 默认使用进程内存。若要用已注册的数据库保存缓存，还需开启 `cache-sql` 并按[缓存手册](docs/CACHE.md)配置后端。

检查启动结果时，确认所需状态和能力都已发布。停止宿主时等待插件完成排空与停机。首次接入可对照以下来源。

- [本包 feature 与可选依赖](Cargo.toml)
- [通用交付（`delivery`）](docs/DELIVERY.md) · [嵌入式 Web SSR（`web_ssr`）](docs/WEB-SSR.md) · [Native Shell（`nsh`）](docs/NSH.md)
- [主包导出的类型](../kxed/src/plugins/mod.rs)
- [自定义宿主示例](../../tests/repo/fixtures/direct-plugin-consumer)

[源码仓库](https://github.com/StringKe/kxed) · [kxed 主包](https://crates.io/crates/kxed)
