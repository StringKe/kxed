# minigame-sandbox

演示 PixiJS 8 小游戏（`@kxed/game-core` + `@kxed/game-pixi` + `@kxed/game-web`）与跨源宿主页面（`@kxed/solid` 的 `createSubAppHost`）通过沙箱 `iframe` 与 `MessageChannel` 联调 `kxed_sub_rpc` v1 协议。

## 运行步骤

先在 `clients/solid` 与 `clients/game` 完成构建，再安装并启动两个不同 Origin 的本地静态端口：

```bash
cd examples/minigame-sandbox
npm install
npm run build
npm run serve:host   # 宿主页面 http://127.0.0.1:4173/host.html
npm run serve:game   # 游戏沙箱 http://127.0.0.1:4174/game.html
```

打开 `http://127.0.0.1:4173/host.html` 即可实测跨源握手、暂停/恢复联动 `MasterClock`、宿主静音优先、安全区 `--kxed-safe-area-*` 注入、`en-IN` / `hi-IN` / `ur-IN`（RTL）实时切换与成绩上报。
