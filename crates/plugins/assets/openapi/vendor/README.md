# Scalar 浏览器资源

[OpenAPI 参考页](../../../docs/OPENAPI.md) 使用 Scalar 1.74.0 的 standalone 构建。[`page.rs`](../../../src/openapi/page.rs) 用 `include_bytes!` 嵌入文件。浏览器从同源路径 `<docs_path>/scalar.js?v=1.74.0` 加载脚本，初始化选项由 `<docs_path>/init.js` 提供。

主脚本按不可变资源缓存一年。版本参数来自 `SCALAR_VERSION`。升级时需同时替换资源和版本号，重新构建后检查脚本地址和内容摘要。

| 本地文件 | 发布来源 | SHA-256 |
| --- | --- | --- |
| [scalar-api-reference.js](scalar-api-reference.js) | [Scalar 1.74.0 standalone](https://cdn.jsdelivr.net/npm/@scalar/api-reference@1.74.0/dist/browser/standalone.js) | `ea680608a3edc8fc3a27d6259d99ae8884d7061ee0149b166c01b45edb17bb73` |

## 许可证

| 文件 | 上游 | 许可证 | 版权人 | 正文来源 |
| --- | --- | --- | --- | --- |
| `LICENSE-scalar` | Scalar API Reference | MIT | Scalar（2023-present） | `https://github.com/scalar/scalar/blob/main/LICENSE`，npm 包不带许可证文件 |

standalone 构建打包了 Scalar 的依赖，这些依赖的 `@license` 注释原样留在 `scalar-api-reference.js` 里。

## 升级 Scalar

1. `npm view @scalar/api-reference version` 查最新稳定版。
2. 把上面地址里的版本号换成新版本，用 `curl -fsSL -o scalar-api-reference.js <地址>` 下载，不用 bundler 再打包。
3. `shasum -a 256 scalar-api-reference.js` 计算校验值，更新本文件的版本、地址与 SHA-256。
4. 更新 `crates/plugins/src/openapi/page.rs` 的 `SCALAR_VERSION`，页面里的脚本地址随之换查询串，浏览器缓存失效。
5. 上游许可证或版权人有变化时，用上游的 `LICENSE` 替换 `LICENSE-scalar`，同步上表。
6. 在仓库根目录执行以下检查。页面测试核对 CSP、同源脚本和缓存响应，文件摘要用上表单独核对。

```bash
shasum -a 256 crates/plugins/assets/openapi/vendor/scalar-api-reference.js
cargo test --locked -p kxed-plugins --features openapi --test openapi_integration
```
