# Vendored browser assets

版本固定为 Alpine.js 3.17.5 的 CSP 构建，Layout 必须按 Morph -> Livecell runtime -> 第三方 before_alpine 脚本 -> Alpine CSP 构建加载。CSP 构建不用 `Function` 或 AsyncFunction 求值表达式，页面因此不需要 `script-src 'unsafe-eval'`；表达式只支持 Alpine CSP 子集，见 `plugins/livecell/engine/docs/LIVECELL.md`。

- `alpine-morph.min.js`: `https://cdn.jsdelivr.net/npm/@alpinejs/morph@3.17.5/dist/cdn.min.js`, SHA-256 `40741b6d946e9c7e01787d8fefead1c1537a20cf7203726be648cda9d2c9f375`
- `alpine-csp.min.js`: `https://cdn.jsdelivr.net/npm/@alpinejs/csp@3.17.5/dist/cdn.min.js`, SHA-256 `48c170c92032e527cbae71b8ce75cf1f96ca06fa869a6120ef0fe438d8e92c36`

两份构建来自同一个上游仓库，许可证正文在 `LICENSE-alpine`：

| 文件 | 上游 | 许可证 | 版权人 | 正文来源 |
| --- | --- | --- | --- | --- |
| `LICENSE-alpine` | Alpine.js（`@alpinejs/csp`、`@alpinejs/morph`） | MIT | Caleb Porzio and contributors（2019-2025） | `https://github.com/alpinejs/alpine/blob/v3.17.5/LICENSE.md`，npm 包不带许可证文件 |

升级时替换两份官方 `cdn.min.js`、更新 `ALPINE_VERSION` 和本文件校验值，不要用 bundler 再打包 Alpine。Morph 与 CSP 构建必须同版本。`LICENSE-alpine` 换成新版本 tag 下的 `LICENSE.md`。
