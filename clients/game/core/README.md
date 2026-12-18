# @kxed/game-core

基于 `@kxed/solid` 的 2D 小游戏核心时钟、音频、多语言与宿主桥接库。

## 导出能力

- `MasterClock`：按秒数 `dt` 驱动 60/90/120fps 一致流速，内置 `QualityTier` 动态降级，并订阅 `@kxed/solid` 的 `PlatformAdapter` 处理切后台挂起与低内存降级。
- `AudioController`：`bgm`/`sfx`/`voice` 三轨音量与静音管理、托管式手势解锁（默认按指针类型采用鼠标按下 `pointerdown`、触摸与笔抬起 `pointerup`/`touchend` 及 `click`/`keydown` 并自动忽略 `keydown` 的 `repeat === true` 键盘长按重复事件，可通过 `gestureUnlock.pointerTriggers`、`capture` 与 `requireTrusted` 配置；同一次手势的冒泡、兼容伴生事件以及通过 `unlock({ restartIfPending, gesture })` 透传的原生事件、`TouchEvent.changedTouches` 内的 `Touch` 对象、带 `nativeEvent` 的包装事件或自定义标识均在托管与主动调用间双向共享去重，不传 `gesture` 保持旧行为；同一目标同配置按引用计数只挂一份监听；首次 `resume()` 悬挂且后端仍未 running 时，可信新手势可放弃旧尝试并按尝试代号重启解锁，旧尝试晚到或 `dispose()` 后晚到均不得覆盖状态或重挂监听；iOS 切后台 `resume()` 失败或系统音频中断时自动回退至 `locked` 并重挂监听，`dispose()` 统一释放全部监听器与订阅并加守卫）、宿主静音优先覆盖（`setHostMuted`）及切后台自动静音恢复。
- `createGameBridge`：小游戏高层宿主桥接 Facade，提供 `whenReady` 初始上下文、Safe Area CSS 变量（`--kxed-safe-area-*`）自动注入、`bindRuntime`（一键联动 `MasterClock`、`AudioController`、`ViewportAdapter` 与全局异常捕获）、加载与游玩防重复状态机（`reportLoadingProgress`/`loadingFinished`/`gameplayStart`/`gameplayStop`/`quit`）、命名空间隔离与无痕兜底 `storage`、仅内存缓存的 `getSessionTicket`、`submitScore`/`reportMilestone`（不可信客户端输入标记）、白名单 `analytics.track`/`trackEvent`、`reportError`、`share` 与 `openLocalePicker`。
- `createGameI18n`：轻量游戏多语言管理器，严格按 `locale -> base -> defaultLocale` 回落，支持内置启动词条立即可用与异步分段加载完整词典、`prepare(locale)` / `commit()` 分离（便于与 Pixi 语言图集原子提交）、加载失败保留旧词典及按请求序号丢弃过期切换，并自动同步 `document.documentElement.lang`/`dir` 与全系统字体栈（覆盖印度多书写系统行高与乌尔都语 RTL Naskh 字体栈，零网页字体）。

## 安装

```bash
npm install @kxed/solid@0.0.19-alpha @kxed/game-core@0.0.19-alpha solid-js @solidjs/web
```

完整接入指南见仓库 [NPM-PACKAGES.md](../../../docs/how-to/NPM-PACKAGES.md)。
