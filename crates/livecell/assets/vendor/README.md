# 浏览器依赖

升级时保留上游压缩文件、换行和版权声明，随包附上许可证。同步修改下列版本与校验值。升级 Alpine 时也要更新 [ALPINE_VERSION](../../src/page/mod.rs)。

| 依赖 | 固定来源 | 加载方式 |
| --- | --- | --- |
| Alpine.js 3.17.5 | [CSP 构建](https://cdn.jsdelivr.net/npm/@alpinejs/csp@3.17.5/dist/cdn.min.js) | 依次加载 Livecell 运行时、`before_alpine` 脚本和 Alpine。表达式遵循 [CSP 子集](../../docs/LIVECELL.md#alpine-csp-子集) |
| Trix 2.1.19 | [dist](https://cdn.jsdelivr.net/npm/trix@2.1.19/dist/) | 用于富文本编辑，内含 DOMPurify |
| Prism 1.30.0 | [npm 包](https://cdn.jsdelivr.net/npm/prismjs@1.30.0/) | 先加载 `prism.min.js`（内含 markup、CSS、clike 和 JavaScript），再加载其他语言 |
| Apache ECharts 6.1.0 | [dist](https://cdn.jsdelivr.net/npm/echarts@6.1.0/dist/) | 仅图表页经 `/_livecell/assets/` 同源加载 |

## 文件校验

在本目录执行 `shasum -a 256 *.min.js`。表中按仓库文件原始字节计算，包含 Prism 语言文件末尾的换行。

| 文件 | SHA-256 |
| --- | --- |
| `alpine-csp.min.js` | `48c170c92032e527cbae71b8ce75cf1f96ca06fa869a6120ef0fe438d8e92c36` |
| `echarts.min.js` | `b66b25aeb4df84e33199dc21694014d336d222cbd9deb0e5a7c14bd6aa0d0fd0` |
| `prism-bash.min.js` | `382ccfe45bb96fabd975575c3c20b8cc65f5c355d67771bfecd819eaf1c457e3` |
| `prism-json.min.js` | `7ca1acd963d430446893405c927286a0bc99fa33b7bd3247e4e23a723b2796ec` |
| `prism-python.min.js` | `384a268a60214b8fdde8f635959218251fc1101d98a1c51266999788800b6e5e` |
| `prism-rust.min.js` | `ad2a86c5707c4a3f7a9d6355c2e3acc2a382fa1a036e06a3a0f928a7a0ba888b` |
| `prism-sql.min.js` | `2eece4b1c4ebacb848ad9a49c5f085d4d26d57cde2a2786a4bc1369975f24742` |
| `prism-toml.min.js` | `4f653c1ef33f585721b5f08a2d72b0635422aad822455bf3d6572b4c993022de` |
| `prism-yaml.min.js` | `cb2defba30e9305e8b27fb2315f4b41a82380cd8a4e53db48c7ac9ba2f02b7ee` |
| `prism.min.js` | `ed5ea2ce218febaea989b0734596bf218694488a4e92b6f107c6536d5675e04b` |
| `trix.umd.min.js` | `5dcaa7c434ae9f3cf1a53651ea74bfad10cd6423c72cb86a8694969aaff67e51` |

## 许可证

| 文件 | 上游 | 许可证 | 版权人 | 正文来源 |
| --- | --- | --- | --- | --- |
| `LICENSE-alpine` | Alpine.js（`@alpinejs/csp`） | MIT | Caleb Porzio and contributors（2019-2025） | `https://github.com/alpinejs/alpine/blob/v3.17.5/LICENSE.md`，npm 包不带许可证文件 |
| `LICENSE-prism` | Prism，`prism*.min.js` | MIT | Lea Verou（2012） | npm 包 `prismjs@1.30.0` 的 `LICENSE` |
| `LICENSE-trix` | Trix，`trix.umd.min.js` | MIT | 37signals, LLC | npm 包 `trix@2.1.19` 的 `LICENSE` |
| `LICENSE-dompurify` | DOMPurify 3.4.2，打包在 `trix.umd.min.js` 里 | Apache-2.0 或 MPL-2.0 | Dr.-Ing. Mario Heiderich, Cure53 | `https://github.com/cure53/DOMPurify/blob/3.4.2/LICENSE` |
| `LICENSE-echarts` | Apache ECharts，`echarts.min.js` | Apache-2.0 | Apache Software Foundation | npm 包 `echarts@6.1.0` 的 `LICENSE` |
| `LICENSE-floating-ui` | Floating UI（`@floating-ui/dom` 1.8.0 及其 `core`、`utils`），由 `vp run bundle` 打包进 `kxed-*.js`，不在本目录单独放文件，版本钉在 `package.json` | MIT | Floating UI contributors（2021 起） | npm 包 `@floating-ui/dom@1.8.0` 的 `LICENSE`，`core` 与 `utils` 内容相同 |
