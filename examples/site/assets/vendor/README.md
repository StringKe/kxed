# Vendored browser assets

`mermaid.min.js` 是上游 npm 包 `mermaid@12.3.0` 的浏览器构建，逐字节取自发布物，不经过任何 bundler 重新打包。它把 `globalThis.mermaid` 作为 IIFE 暴露，只有文档页面里出现 mermaid 图示时，`assets/diagrams.js` 才会按需请求它（路由 `/vendor/mermaid.min.js` 由 `src/assets.rs` 编进 binary 提供）。

- `mermaid.min.js`: `https://registry.npmjs.org/mermaid/-/mermaid-12.3.0.tgz` 里 dist 目录下的 `mermaid.min.js`，SHA-256 `336df803d87a38b70a01e736e666c8f7601d2ce42f5e47c8fafe5d721074b9a3`
- 整个 npm 包 `mermaid-12.3.0.tgz`（`npm pack mermaid@12.3.0`）的 SHA-256 是 `be0684e8d20bfc874df12c0f04927a5c482f57f2200eec54cca52a4583fd4040`

| 文件 | 上游 | 许可证 | 版权人 | 正文来源 |
| --- | --- | --- | --- | --- |
| `LICENSE-mermaid` | mermaid | MIT | Knut Sveidqvist（2014-2022） | 同一个 npm 包根目录下的 LICENSE |

`mermaid.min.js` 内联了 d3、dagre、dompurify、khroma 等依赖，它们各自的许可证声明保留在文件内的 `/*! */` 注释里。

升级时用 `npm pack mermaid@<新版本>` 取出 dist 目录下的 `mermaid.min.js` 与根目录下的 LICENSE 替换这两份文件，并更新本文件的版本与校验值。
