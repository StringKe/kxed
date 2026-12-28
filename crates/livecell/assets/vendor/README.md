# 浏览器依赖

Livecell 将下表中的脚本与样式随应用分发，页面从同源资源路径加载。表中链接用于核对上游版本。应用运行时无需从这些网址下载脚本。

[默认资源](../../src/asset/mod.rs)先执行主题脚本，再加载运行时和声明为 `before_alpine` 的扩展，最后初始化 Alpine。页面差异更新由 [View Patcher](../../web/src/runtime/dom/view-patcher.ts) 处理。自定义脚本的插入位置见[文档渲染](../../src/page/document.rs)。

| 依赖 | 固定来源 | 加载方式 |
| --- | --- | --- |
| Alpine.js 3.17.5 | [CSP 构建](https://cdn.jsdelivr.net/npm/@alpinejs/csp@3.17.5/dist/cdn.min.js) | 依次加载 Livecell 运行时、`before_alpine` 脚本和 Alpine。表达式遵循 [CSP 子集](../../docs/LIVECELL.md#alpine-csp-子集) |
| Prism 1.30.0 | [npm 包](https://cdn.jsdelivr.net/npm/prismjs@1.30.0/) | [代码编辑器](../../src/sdui/fields/code_editor/mod.rs)先加载 `prism.min.js`（内含 markup、CSS、clike 和 JavaScript），再按[语言映射](../../src/sdui/fields/code_editor/syntax.rs)加载扩展语法 |
| Apache ECharts 6.1.0 | [压缩构建](https://cdn.jsdelivr.net/npm/echarts@6.1.0/dist/echarts.min.js) | [图表渲染器](../../src/sdui/widgets/chart/render.rs)按需加载 ECharts、驱动和图表样式 |
| Floating UI DOM 1.8.0 | [依赖清单](../../web/package.json)与[锁文件](../../web/package-lock.json) | [浮层定位](../../web/src/runtime/behavior/floating.ts)通过构建工具打入组件脚本，无独立压缩文件 |
| Jodit 4.22.3 | [npm 包](https://cdn.jsdelivr.net/npm/jodit@4.22.3/)的 `es2021` 构建 | [富文本字段](../../web/src/components/rich-text/loader.ts)按配置加载 `jodit.min.js` 与 `jodit.min.css`，付费版与云端版换成应用给的地址 |
| Ace 1.43.3 | [npm 包](https://cdn.jsdelivr.net/npm/ace-builds@1.43.3/)的 `src-min-noconflict` | 切到 HTML 模式时由 Jodit 依次加载，版本与 Jodit 默认一致 |
| js-beautify 1.14.4 | [npm 包](https://cdn.jsdelivr.net/npm/js-beautify@1.14.4/) | 点「整理格式」时加载 `beautify.js`、`beautify-css.js`、`beautify-html.js` |

## 文件校验

在本目录执行 `shasum -a 256 *.js *.css` 查看摘要。要自动核对缺失文件、新增文件和字节变化，可直接运行下列命令。它按原始字节计算，包含 Prism 语言文件末尾的换行。

```bash
python3 - <<'PY'
import hashlib, pathlib, re

text = pathlib.Path("README.md").read_text(encoding="utf-8")
expected = dict(re.findall(r"^\| `([^`]+\.(?:js|css))` \| `([0-9a-f]{64})` \|$", text, re.M))
actual = {p.name: hashlib.sha256(p.read_bytes()).hexdigest()
          for p in pathlib.Path(".").iterdir() if p.suffix in (".js", ".css")}
changed = sorted(k for k in expected.keys() | actual.keys() if expected.get(k) != actual.get(k))
if not expected or changed:
    raise SystemExit(f"校验失败，请检查文件和摘要表 {changed}")
print(f"已核对 {len(expected)} 个文件")
PY
```

| 文件 | SHA-256 |
| --- | --- |
| `ace-ext-searchbox.min.js` | `ef9c2e9285518fa5e16b6f73d25c464ece1a541ed6387da4449bf8a6d913e982` |
| `ace-mode-html.min.js` | `5bcfa6e1021dece0d3e66eccdd5d622bf9c26917e42e553583a52f216aa5cce1` |
| `ace-theme-chrome.min.js` | `2131ded9bfd8835cab931b89f67f0d1cea4f7abf4b67515a9b069f74231354ce` |
| `ace-theme-idle_fingers.min.js` | `8dfd721894ae1dd20c0a2eb8f13846691536b300f02917030d040476255cefe5` |
| `ace.min.js` | `d501268416cea35288e8dd07052907ff56340a00b2e26de86fc5595251e7e37c` |
| `alpine-csp.min.js` | `48c170c92032e527cbae71b8ce75cf1f96ca06fa869a6120ef0fe438d8e92c36` |
| `beautify-css.js` | `904527990fed0a2f958b82d9cc06e1b2bdb5e7aacf311603b2bc550b1ead4a09` |
| `beautify-html.js` | `918bebfbb2a17a3dc8a7fe60103ad0521c19e0b544d9768d04fe12e0115277a4` |
| `beautify.js` | `49bb8a0779583fafaf1d62dfbce5261b7796f538e0749bb997df3d69756f1a11` |
| `echarts.min.js` | `b66b25aeb4df84e33199dc21694014d336d222cbd9deb0e5a7c14bd6aa0d0fd0` |
| `jodit.min.css` | `92b37d539f70e95b91e26bd05d3b0451a510b3b40dcc74309bd23ad45443fce7` |
| `jodit.min.js` | `2bc79bde5576cb006cfbe352e2293d440fa352da09bf011e75af000272854d7f` |
| `prism-bash.min.js` | `382ccfe45bb96fabd975575c3c20b8cc65f5c355d67771bfecd819eaf1c457e3` |
| `prism-json.min.js` | `7ca1acd963d430446893405c927286a0bc99fa33b7bd3247e4e23a723b2796ec` |
| `prism-python.min.js` | `384a268a60214b8fdde8f635959218251fc1101d98a1c51266999788800b6e5e` |
| `prism-rust.min.js` | `ad2a86c5707c4a3f7a9d6355c2e3acc2a382fa1a036e06a3a0f928a7a0ba888b` |
| `prism-sql.min.js` | `2eece4b1c4ebacb848ad9a49c5f085d4d26d57cde2a2786a4bc1369975f24742` |
| `prism-toml.min.js` | `4f653c1ef33f585721b5f08a2d72b0635422aad822455bf3d6572b4c993022de` |
| `prism-yaml.min.js` | `cb2defba30e9305e8b27fb2315f4b41a82380cd8a4e53db48c7ac9ba2f02b7ee` |
| `prism.min.js` | `ed5ea2ce218febaea989b0734596bf218694488a4e92b6f107c6536d5675e04b` |

## 升级后检查

1. Alpine、ECharts、Prism 语言文件、Jodit、Ace 与 js-beautify（共 19 个）由 npm 开发依赖提供。在 `crates/livecell/web` 改 `package.json` 里对应包的版本（写死，不带 `^` 和 `~`），执行 `npm install --ignore-scripts`，再执行 `npm run vendor` 复制到本目录。`node build/copy-vendor.mjs --check` 只比较不写。Prism 语言文件在上游文件末尾补一个换行，与摘要表一致。复制后更新上方表格的版本、SHA-256 和许可证，升级 Alpine 时还要同步 [ALPINE_VERSION](../../src/page/mod.rs)。
2. `prism.min.js` 是 jsDelivr 用 Terser 合并压缩的文件，npm 包里没有，仍按上表链接手工下载。保留上游压缩文件、换行和版权声明，核实差异后再更新版本和 SHA-256。
3. 升级 Prism 时用[代码编辑器测试](../../src/sdui/fields/code_editor/tests.rs)核对核心脚本先于语言文件。升级 ECharts 时用[图表测试](../../src/sdui/widgets/tests/chart.rs)确认普通统计卡没有多加载图表资源。
4. 升级 Floating UI 时同步更新依赖、锁文件和许可证。在 `crates/livecell/web` 执行 `npm ci` 和 `npm run build`，按照[构建入口](../../web/build/bundles.ts)核对输出，并复查[浮层定位测试](../../web/tests/integration/floating-fly.browser.test.mjs)。
5. 升级 Jodit 时只在同一主版本内升（[加载器](../../web/src/components/rich-text/loader.ts)拒绝其他主版本），同时把 Ace 与 js-beautify 换成新版 Jodit 默认地址里的版本。执行 `npm run vendor` 与 `vp run bundle`，复查 `richtext-*` 测试。

## 许可证

| 文件 | 上游 | 许可证 | 版权人 | 正文来源 |
| --- | --- | --- | --- | --- |
| `LICENSE-alpine` | Alpine.js（`@alpinejs/csp`） | MIT | Caleb Porzio and contributors（2019-2025） | `https://github.com/alpinejs/alpine/blob/v3.17.5/LICENSE.md`，npm 包不带许可证文件 |
| `LICENSE-prism` | Prism，`prism*.min.js` | MIT | Lea Verou（2012） | npm 包 `prismjs@1.30.0` 的 `LICENSE` |
| `LICENSE-echarts` | Apache ECharts，`echarts.min.js` | Apache-2.0 | Apache Software Foundation | npm 包 `echarts@6.1.0` 的 `LICENSE` |
| `LICENSE-floating-ui` | Floating UI（`@floating-ui/dom` 1.8.0 及其 `core`、`utils`），由 `vp run bundle` 打包进 `kxed-*.js`，不在本目录单独放文件，版本钉在 `package.json` | MIT | Floating UI contributors（2021 起） | npm 包 `@floating-ui/dom@1.8.0` 的 `LICENSE`，`core` 与 `utils` 内容相同 |
| `LICENSE-jodit` | Jodit，`jodit.min.js` 与 `jodit.min.css` | MIT | Valerii Chupurnov（2013 起） | npm 包 `jodit@4.22.3` 的 `LICENSE.txt` |
| `LICENSE-ace` | Ace，`ace*.min.js` | BSD-3-Clause | Ajax.org B.V.（2010） | npm 包 `ace-builds@1.43.3` 的 `LICENSE` |
| `LICENSE-js-beautify` | js-beautify，`beautify*.js` | MIT | Einar Lielmanis、Liam Newman 及贡献者（2007 起） | npm 包 `js-beautify@1.14.4` 的 `LICENSE` |
