# MMDB 测试夹具

三个文件逐字节取自 MaxMind 的 [MaxMind-DB](https://github.com/maxmind/MaxMind-DB) 仓库 `test-data/` 目录，提交 `1b0113ab55f0428c00fe30b9709742ac52f4e9cc`（2026-10-22），按该仓库的 Apache-2.0 或 MIT 双许可（`LICENSE-APACHE`、`LICENSE-MIT`）使用。地址与期望值取自同一提交的 `source-data/*.json`。

| 文件 | 内容 |
| --- | --- |
| `GeoIP2-Country-Test.mmdb` | 只有国家 |
| `GeoIP2-Enterprise-Test.mmdb` | 国家、一级行政区与 `traits.autonomous_system_number` |
| `GeoLite2-ASN-Test.mmdb` | 只有顶层 `autonomous_system_number` |
