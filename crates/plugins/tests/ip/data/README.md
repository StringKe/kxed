# MMDB 测试夹具

[IP 查询测试](../integration/lookup.rs)分别使用国家、企业和 ASN 三种样本，验证同一个提取器如何处理不完整的字段。这些文件只包含测试地址，应用部署时需另配真实 MMDB。配置和更新方法见 [IP 手册](../../../docs/IP.md)。

- 原文件取自 [MaxMind-DB 测试数据](https://github.com/maxmind/MaxMind-DB/tree/1b0113ab55f0428c00fe30b9709742ac52f4e9cc/test-data)，版本为 `1b0113ab55f0428c00fe30b9709742ac52f4e9cc`（2026-10-22）。
- 使用 Apache-2.0 或 MIT 双许可，见同一提交的 [LICENSE-APACHE](https://github.com/maxmind/MaxMind-DB/blob/1b0113ab55f0428c00fe30b9709742ac52f4e9cc/LICENSE-APACHE) 和 [LICENSE-MIT](https://github.com/maxmind/MaxMind-DB/blob/1b0113ab55f0428c00fe30b9709742ac52f4e9cc/LICENSE-MIT)。

| 文件 | 有效字段 | SHA-256 |
| --- | --- | --- |
| `GeoIP2-Country-Test.mmdb` | 国家 | `fc12d6470b35b70bd3e4534dd433d3e262a6c73f7682f85c344e832d4190f02b` |
| `GeoIP2-Enterprise-Test.mmdb` | 国家、一级行政区与 `traits.autonomous_system_number` | `3e3626c9542c1484709603fa78e1aa45104ebf43842155a0ff57e3ede2cc4b62` |
| `GeoLite2-ASN-Test.mmdb` | 顶层 `autonomous_system_number` | `a0f9e8614ad582ba1af3eeb18ead666f73ad6e4cbd5280f80d5d4d95bbe6c3f1` |

升级时从同一提交的 `source-data/` 核对样本地址和期望值，更新文件、版本和摘要。随后在仓库根目录复查。

```bash
shasum -a 256 crates/plugins/tests/ip/data/*.mmdb
cargo test --locked -p kxed-plugins --features client-meta-ip --test ip_integration
```
