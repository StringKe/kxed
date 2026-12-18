# 验证 nsh 服务端渲染和水合

浏览器接管前可以读手记、输入文字和跳转。接管后应保留输入、绘制海拔图并启用收藏。收藏和笔记只保留在当前页面。构建时使用 Node 和 nsh，运行时由 Rust 加载站点文件。

## 运行示例

准备 Node.js 22.3 以上、npm 和带 Web runtime 的 nsh 0.9.0。构建脚本会核对 nsh 版本。若使用 mise，先设置 `export NSH_BIN="$(mise where github:longbridge/nsh@0.9.0)/bin/nsh"`。独立安装的 runtime 用 `NSH_RUNTIME` 指向含 `web/` 的目录。在仓库根目录执行以下命令。

```sh
builder=crates/plugins/src/nsh/ssr/build
demo=crates/kxed/examples/nsh-ssr
npm ci --prefix "$builder"
node "$builder/build.mjs" "$demo/app" target/nsh-site
cargo run --locked -p kxed --features nsh-ssr --example nsh-ssr
```

打开[手记 42](http://127.0.0.1:8080/notes/42)。根路径与 `/notes/42` 显示「沿着潮线走」，下一篇 `/notes/43` 显示「山谷里的第一班车」。可用 `KXED__SERVER__HTTP__BIND` 设置其他监听地址。下方浏览器脚本默认访问 `127.0.0.1:8080`。

站点缺失时检查 `target/nsh-site` 或设置 `NSH_SSR_DIR`。构建完成后，`server/` 下应有 `bundle.js` 和 `build-id`，`web/` 下应有 `index.html`。校验失败时重新构建并一起切换双端产物。对外只公开 `web/`。

## 验证

保留服务进程，另开终端。首条命令需要 ego-browser。

```sh
ego-browser nodejs < crates/kxed/examples/nsh-ssr/verify.mjs
npm test --prefix crates/plugins/src/nsh/ssr/build
cargo test --locked -p kxed-plugins --features nsh-ssr --lib nsh::
```

浏览器脚本先打印本次临时输出目录，检查通过后写入 `results.json`。可按下表核对截图与结果。

| 阶段 | 应观察到的行为 |
| --- | --- |
| `before`、`typed` | 首次 HTML 已含正文和下一篇链接，返回 `private, no-store`。脚本暂未加载时可以输入「海边散步」并选中文字，图表与收藏尚未启用 |
| `after`、`wide` | 客户端只接管一次，输入值、焦点和选区保留。图表已绘制，收藏和取消都生效，宽屏重排后输入仍在 |
| `next` | 跳到 `/notes/43` 后正文和 canonical 都更新，新页面输入框为空 |
| `failure`、`recovered` | WebAssembly 加载失败时仍能阅读正文，恢复网络后点击「Reload」，图表和输入回显重新可用 |

脚本还检查 `/notes/missing`、`/server/bundle.js` 和 `/missing.wasm` 都返回 404。若任一路径意外返回首页，先检查静态目录和 SPA 回退设置。

[加载页面数据](main.rs) · [页面组件](app/App.tsx) · [构建与部署限制](../../../plugins/docs/NSH.md)
