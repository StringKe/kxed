# @kxed/game-core

基于 `@kxed/solid` 的 2D 小游戏核心时钟与音频控制库。

## 导出能力

- `MasterClock`：按秒数 `dt` 驱动 60/90/120fps 一致流速，内置 `QualityTier` 动态降级，并订阅 `@kxed/solid` 的 `PlatformAdapter` 处理切后台挂起与低内存降级。
- `AudioController`：`bgm`/`sfx`/`voice` 三轨音量与静音管理、首次手势解锁及切后台自动静音恢复。

## 安装

```bash
npm install @kxed/solid@0.0.19-alpha @kxed/game-core@0.0.19-alpha solid-js @solidjs/web
```

完整接入指南见仓库 [NPM-PACKAGES.md](../../../docs/how-to/NPM-PACKAGES.md)。
