# Vendored browser assets

API 参考页使用 Scalar 1.74.0 的 standalone 浏览器构建（MIT），逐字节等于上游发布物，由 `crates/plugins/src/openapi/page.rs` 用 `include_bytes!` 编进 crate，在 `<docs_path>/scalar.js` 同源提供，页面 CSP 因此只放行 `script-src 'self'`。

- `scalar-api-reference.js`: `https://cdn.jsdelivr.net/npm/@scalar/api-reference@1.74.0/dist/browser/standalone.js`, SHA-256 `ea680608a3edc8fc3a27d6259d99ae8884d7061ee0149b166c01b45edb17bb73`

许可证：

| 文件 | 上游 | 许可证 | 版权人 | 正文来源 |
| --- | --- | --- | --- | --- |
| `LICENSE-scalar` | Scalar API Reference | MIT | Scalar（2023-present） | `https://github.com/scalar/scalar/blob/main/LICENSE`，npm 包不带许可证文件 |

standalone 构建打包了 Scalar 的依赖，这些依赖的 `@license` 注释原样留在 `scalar-api-reference.js` 里。

升级步骤：

1. `npm view @scalar/api-reference version` 查最新稳定版。
2. 把上面地址里的版本号换成新版本，用 `curl -fsSL -o scalar-api-reference.js <地址>` 下载，不用 bundler 再打包。
3. `shasum -a 256 scalar-api-reference.js` 计算校验值，更新本文件的版本、地址与 SHA-256。
4. 更新 `crates/plugins/src/openapi/page.rs` 的 `SCALAR_VERSION`，页面里的脚本地址随之换查询串，浏览器缓存失效。
5. 上游许可证或版权人有变化时，用上游的 `LICENSE` 替换 `LICENSE-scalar`，同步上表。
