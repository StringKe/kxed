# kxed-plugins

业务应用在 `kxed` 上开启所需 feature。按用途查[插件目录](docs/README.md)，完整示例见 [plugin-stack](../../examples/plugin-stack/README.md)。

## 独立宿主

直接依赖 `kxed-plugins` 时，默认不编译任何插件。下面启用 SQLite 与缓存。

```toml
[dependencies]
kxed-plugins = { version = "0.0.19-alpha", features = ["seaorm-sqlite", "cache"] }
```

从 `kxed_plugins::seaorm` 和 `kxed_plugins::cache` 导入插件。通过 [PluginManager](../core/docs/PLUGIN.md) 声明依赖、提供配置，并检查启动和停机结果。

- [本包 feature 与可选依赖](Cargo.toml)
- [通用交付（`delivery`）](docs/DELIVERY.md) · [嵌入式 Web SSR（`web_ssr`）](docs/WEB-SSR.md) · [Native Shell（`nsh`）](docs/NSH.md)
- [主包导出的类型](../kxed/src/plugins/mod.rs)
- [自定义宿主示例](../../tests/repo/fixtures/direct-plugin-consumer)

[源码仓库](https://github.com/StringKe/kxed) · [kxed 主包](https://crates.io/crates/kxed)
