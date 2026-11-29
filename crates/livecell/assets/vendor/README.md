# Vendored browser assets

本目录收录 Livecell 运行时与 SDUI 编辑器字段依赖的第三方浏览器产物。

## Alpine.js（运行时）

版本固定为 Alpine.js 3.17.5 的 CSP 构建，Layout 必须按 Morph -> Livecell runtime -> 第三方 before_alpine 脚本 -> Alpine CSP 构建加载。CSP 构建不用 `Function` 或 AsyncFunction 求值表达式，页面因此不需要 `script-src 'unsafe-eval'`；表达式只支持 Alpine CSP 子集，见 `crates/livecell/docs/LIVECELL.md`。

- `alpine-morph.min.js`: `https://cdn.jsdelivr.net/npm/@alpinejs/morph@3.17.5/dist/cdn.min.js`, SHA-256 `40741b6d946e9c7e01787d8fefead1c1537a20cf7203726be648cda9d2c9f375`
- `alpine-csp.min.js`: `https://cdn.jsdelivr.net/npm/@alpinejs/csp@3.17.5/dist/cdn.min.js`, SHA-256 `48c170c92032e527cbae71b8ce75cf1f96ca06fa869a6120ef0fe438d8e92c36`

## Trix 与 Prism（SDUI 编辑器字段）

Prism 的 component 必须排在 `prism.min.js` 之后加载。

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

## Apache ECharts（SDUI 图表与仪表盘）

Apache ECharts 6.1.0，来源 `https://cdn.jsdelivr.net/npm/echarts@6.1.0/dist/`（与 npm 包 `echarts@6.1.0` 发布物逐字节一致），按需随图表页面经 `/_livecell/assets/` 同源加载：

- `echarts.min.js`, SHA-256 `b66b25aeb4df84e33199dc21694014d336d222cbd9deb0e5a7c14bd6aa0d0fd0`

## 许可证

| 文件 | 上游 | 许可证 | 版权人 | 正文来源 |
| --- | --- | --- | --- | --- |
| `LICENSE-alpine` | Alpine.js（`@alpinejs/csp`、`@alpinejs/morph`） | MIT | Caleb Porzio and contributors（2019-2025） | `https://github.com/alpinejs/alpine/blob/v3.17.5/LICENSE.md`，npm 包不带许可证文件 |
| `LICENSE-prism` | Prism，`prism*.min.js` | MIT | Lea Verou（2012） | npm 包 `prismjs@1.30.0` 的 `LICENSE` |
| `LICENSE-trix` | Trix，`trix.umd.min.js` | MIT | 37signals, LLC | npm 包 `trix@2.1.19` 的 `LICENSE` |
| `LICENSE-dompurify` | DOMPurify 3.4.2，打包在 `trix.umd.min.js` 里 | Apache-2.0 或 MPL-2.0 | Dr.-Ing. Mario Heiderich, Cure53 | `https://github.com/cure53/DOMPurify/blob/3.4.2/LICENSE` |
| `LICENSE-echarts` | Apache ECharts，`echarts.min.js` | Apache-2.0 | Apache Software Foundation | npm 包 `echarts@6.1.0` 的 `LICENSE` |

## 落库要求

使用固定版本的官方 minified 产物，原样落库，保留上游 license 注释与换行，不用 bundler 再打包。`cargo xtask code-shape` 排除 `*/assets/vendor/` 下的浏览器构建；这些产物须逐字节等于上游发布物，不受 350 物理行与连续注释 3 行限制。

升级时替换官方产物，核对文件 SHA-256 并更新本文件的版本与校验值。Alpine Morph 与 CSP 构建必须同版本，同步更新 `ALPINE_VERSION`。
