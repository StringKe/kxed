# minigame-sandbox

[宿主页](src/host.tsx)使用 `@kxed/solid` 的 `createSubAppHost`，在跨源 iframe 中打开[游戏页](src/game.tsx)。游戏通过 `createGameBridge` 握手并接收运行状态。可以逐步核对时钟、音频、语言和分数是否传到另一端。

## 运行步骤

在仓库根目录构建本地依赖和示例。两个页面都从同一份构建产物读取，开发机需要 npm。示例的五个 `@kxed` 依赖用相对目录引用。

```bash
npm ci --prefix clients/fluent
npm --prefix clients/fluent run build
npm ci --prefix clients/solid
npm --prefix clients/solid run build
npm ci --prefix clients/game
npm --prefix clients/game run build
npm install --prefix examples/minigame-sandbox --package-lock=false
npm --prefix examples/minigame-sandbox run typecheck
npm --prefix examples/minigame-sandbox run build
```

在第一个终端启动宿主。

```bash
npm --prefix examples/minigame-sandbox run serve:host
```

在第二个终端从仓库根目录启动游戏。两条命令都会常驻。

```bash
npm --prefix examples/minigame-sandbox run serve:game
```

## 验证两端状态

等两个服务都就绪后打开[宿主页](http://127.0.0.1:4173/host.html)。需要从宿主入口验证桥接，单独打开[游戏页](http://127.0.0.1:4174/game.html)只能看独立运行效果。

| 操作 | 应看到的结果 |
| --- | --- |
| 加载宿主 | 宿主日志出现 `HANDSHAKE ok`，`Game Ready` 变成 `ready` |
| 点 `Pause Game` 再点 `Resume Game` | 宿主暂停状态改变，游戏里的 `ticks` 停止后继续增加 |
| 点 `Mute Host` | 游戏端显示 `mute:true`。宿主静音时，游戏内操作不能自行取消宿主静音 |
| 切换 `Clear SafeArea` 与 `Apply Notch SafeArea` | 设备安全区从上下 44 和 34 切到无刘海再恢复，游戏布局随宿主指令更新 |
| 依次选择 `hi-IN`、`ur-IN`、`en-IN` | 游戏语言和资源包一起切换。乌尔都语显示从右到左的方向，切回英语后恢复从左到右 |
| 游戏内加分两次，再提交 | 每次增加 10 分，宿主的 `Last Score` 收到分数与信任等级。这里验证的是桥接回执，示例没有持久化排行榜 |

握手未完成时核对双方地址。游戏只信任 `http://127.0.0.1:4173`，宿主预期 `http://127.0.0.1:4174`。不要混用 `localhost`，也不要只改其中一个端口。默认握手期限 3 秒，游戏服务较晚启动时刷新宿主页。结束后在两个终端分别按 Ctrl+C。

## 实现与限制

- [游戏逻辑](src/game.tsx)用内置的首屏文案启动，异步加载[完整 FTL](src/locales/en.ftl)和同语言的主题资源，再释放旧作用域。示例用内存资源模拟加载，接入真实资源见 [Pixi 资源包](../../clients/game/pixi/README.md)。
- [沙箱权限](src/host.tsx)按来源和 iframe 窗口校验握手，宿主授予约定的能力。修改协议时同时核对[宿主](../../clients/solid/README.md#嵌入子应用)和[游戏桥接](../../clients/game/core/README.md)。
- [组件接入](../../clients/game/web/README.md)和[文字与动效指南](../../docs/how-to/GAME-UI-MOTION-TEXT.md)解释加载界面、安全区与多语言排版。
