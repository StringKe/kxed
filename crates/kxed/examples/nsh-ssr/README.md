# 验证 nsh 服务端渲染和水合

浏览器接管前可读手记、输入文字和跳转。接管后应保留输入、绘制海拔图，并启用收藏。收藏和笔记仅保存在当前页面。

## 运行示例

准备 Node.js 22.3 以上、npm 和带 Web runtime 的 nsh 0.9.0。在仓库根目录执行。若使用 mise，先设置 `export NSH_BIN="$(mise where github:longbridge/nsh@0.9.0)/bin/nsh"`。独立安装的 runtime 用 `NSH_RUNTIME` 指向含 `web/` 的目录。

```sh
builder=crates/plugins/src/nsh/ssr/build
demo=crates/kxed/examples/nsh-ssr
npm ci --prefix "$builder"
node "$builder/build.mjs" "$demo/app" target/nsh-site
cargo run --locked -p kxed --features nsh-ssr --example nsh-ssr
```

打开[手记 42](http://127.0.0.1:8080/notes/42)，检查图表、收藏和笔记回显。找不到站点时检查 `target/nsh-site` 或设置 `NSH_SSR_DIR`。对外只能公开 `web/` 子目录。

## 验证

保留服务进程，另开终端。首条命令需要 ego-browser。

```sh
ego-browser nodejs < crates/kxed/examples/nsh-ssr/verify.mjs
npm test --prefix crates/plugins/src/nsh/ssr/build
cargo test --locked -p kxed-plugins --features nsh-ssr --lib nsh::
```

浏览器检查会延迟脚本启动，输入文字并选中后再加载脚本。查看 `results.json` 和截图，确认选区保留、Canvas 绘制成功、按钮可切换。

[加载页面数据](main.rs) · [页面组件](app/App.tsx) · [构建与部署限制](../../../plugins/docs/NSH.md)
