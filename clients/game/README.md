# 在 kxed 客户端运行小游戏

从[可挂载画布的最小工程](../../docs/how-to/NPM-PACKAGES.md#最小接入示例)开始。这里是 npm 工作区，`@kxed/game` 本身不发布。选择下列子包，并在宿主和游戏中共用同一份 [@kxed/solid](../solid/README.md)。

| 要做什么 | 包与入口 | 退出时释放 |
| --- | --- | --- |
| 管理帧时间、声音、语言和宿主状态 | [@kxed/game-core](core/README.md) 的 `createMasterClock`、`createAudioController`、`createGameI18n`、`createGameBridge` | 取消场景订阅，最后销毁共享的时钟和控制器 |
| 渲染场景、切换资源和控制动效 | [@kxed/game-pixi](pixi/README.md) 的 `createPixiStageManager`、`createLayerManager`、`createAssetBundleManager`、`bindFluentText` | 先移除场景节点和动画，再释放资源作用域 |
| 把画布接到 Solid 页面 | [@kxed/game-web](web/README.md) 的 `PixiStage`、`GameShell`、`CountdownBar` | 让适配器的 `destroy` 清理本次挂载创建的舞台 |

## 从启动到退出

1. 初始化平台适配器、宿主桥和语言。调用 `whenReady` 后区分宿主与独立运行模式。浏览器只在用户手势中尝试解锁音频。
2. 等画布拿到容器尺寸后初始化舞台。让同一个主时钟推进渲染、动画和倒计时之外的游戏逻辑。需要和服务端同步的截止时间用 `Connection.serverNow()`。
3. 按场景建立资源作用域。加载期间上报进度，场景可用后调用 `loadingFinished`。离开对局时结束游玩状态，关闭页面时释放本次挂载的资源。
4. 分别检查切后台再回到前台、加载途中退出、重进场景和切换语言。共享的纹理应保留到最后一个使用者退出。宿主中断音频后应能通过下一个手势恢复。

按钮、转场、语言图集和文字样例见 [UI、动效与多语言文字](../../docs/how-to/GAME-UI-MOTION-TEXT.md)。本地开发先构建 `../fluent` 和 `../solid`，再在本目录执行 `npm ci && npm run build && npm run typecheck && npm test`。
