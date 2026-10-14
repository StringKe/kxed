# Vendored browser assets

编辑器字段用的第三方浏览器库。Prism 的 component 必须排在 `prism.min.js` 之后加载。

## 来源与校验

下列 SHA-256 是 CDN 上游产物的校验值，用于核对下载结果。

Trix 2.1.19，来源 `https://cdn.jsdelivr.net/npm/trix@2.1.19/dist/`：

- `trix.umd.min.js`, SHA-256 `5dcaa7c434ae9f3cf1a53651ea74bfad10cd6423c72cb86a8694969aaff67e51`

Prism 1.30.0，来源 `https://cdn.jsdelivr.net/npm/prismjs@1.30.0/`：

- `prism.min.js`, SHA-256 `ed5ea2ce218febaea989b0734596bf218694488a4e92b6f107c6536d5675e04b`
- `prism-rust.min.js`, SHA-256 `8ca261bb964333c717703059de8ff81e80a75d52c637913ef6f982da1ee82acb`
- `prism-json.min.js`, SHA-256 `956d86baa5ae7ec4106758f354ac2d140bdcd7fc103dece02f73ed12b8d663e4`
- `prism-bash.min.js`, SHA-256 `6260814110e5182f2956e3bd257429548d9dbf2a9b66a63719b26cf9fac966a7`
- `prism-sql.min.js`, SHA-256 `3fc5f8ce69950ec73adc972f061df42aaea78faa4864709134ea2adc083f3a33`
- `prism-python.min.js`, SHA-256 `ed4385685bcf2d4935c8dbbab4bde16603da1329e092d2bf36c3dadd67e9a85c`
- `prism-yaml.min.js`, SHA-256 `719c8e8b8c344dc9de510c729f65ba840b1502a0a8e7e25e2ad19ee715f65c02`
- `prism-toml.min.js`, SHA-256 `bc71428fec2670d59cda5ad3359615c91892f914f526cf6bfe316fc2ad55aff2`

`prism.min.js` 是 core 加 markup、css、clike、javascript 四种默认语言，其余语言各是一份 component。

## 许可证

| 文件 | 上游 | 许可证 | 版权人 | 正文来源 |
| --- | --- | --- | --- | --- |
| `LICENSE-prism` | Prism，`prism*.min.js` | MIT | Lea Verou（2012） | npm 包 `prismjs@1.30.0` 的 `LICENSE` |
| `LICENSE-trix` | Trix，`trix.umd.min.js` | MIT | 37signals, LLC | npm 包 `trix@2.1.19` 的 `LICENSE` |
| `LICENSE-dompurify` | DOMPurify 3.4.2，打包在 `trix.umd.min.js` 里 | Apache-2.0 或 MPL-2.0 | Dr.-Ing. Mario Heiderich, Cure53 | `https://github.com/cure53/DOMPurify/blob/3.4.2/LICENSE` |

## 落库前的处理

`prism.min.js` 与 `trix.umd.min.js` 各带两个跨行的 license 块注释，超过 `cargo xtask code-shape` 的连续注释 3 行上限。落库前把每个跨行块注释压成单个物理行：逐行去掉首尾空白后用单个空格连接，注释文本逐字保留，JS 语义不变。两份文件因此各是 2 个物理行。其余文件没有块注释，原样落库。

Prism 的第二个块是上游自己的 license banner，不在文件开头，所以只处理头部是不够的，要扫完整个文件。

必须用官方 minified 产物。code-shape 的 350 物理行上限对 vendor 文件没有豁免，未压缩的 `prism.js` 是 1946 行。

升级时替换官方产物、重做上面的注释压行、更新本文件的版本与校验值，不要用 bundler 再打包。许可证文件换成新版本的上游正文，Trix 打包的 DOMPurify 版本以 `trix.umd.min.js` 里的 banner 为准。
