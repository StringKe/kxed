# MMDB 测试夹具

IP 查询测试使用 [MaxMind-DB](https://github.com/maxmind/MaxMind-DB) 的 `test-data/` 原文件。更新时从同一提交的 `source-data/*.json` 核对地址与期望值。

- 版本为 `1b0113ab55f0428c00fe30b9709742ac52f4e9cc`（2026-10-22）。
- 使用 Apache-2.0 或 MIT 双许可，见 `LICENSE-APACHE`、`LICENSE-MIT`。

| 文件 | 内容 |
| --- | --- |
| `GeoIP2-Country-Test.mmdb` | 只有国家 |
| `GeoIP2-Enterprise-Test.mmdb` | 国家、一级行政区与 `traits.autonomous_system_number` |
| `GeoLite2-ASN-Test.mmdb` | 只有顶层 `autonomous_system_number` |
