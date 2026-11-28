# kxed 品牌物料

本目录集中维护 `kxed` 的标准标志、明暗横幅、社交分享卡片、Web Favicon 与 Tauri 桌面端应用图标，供官网（`kxed.dev`）、仓库门面与官方示例直接引用。

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="banner-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="banner-light.svg">
    <img alt="kxed 品牌横幅" src="banner-light.svg" width="100%">
  </picture>
</p>

## 图形与色彩规范

标志在 `64×64` 几何网格上以 `45°` 斜切构成 `K` 字结构：左侧垂直主干代表单一可执行文件，右侧双层等宽斜向切面代表请求、任务与有状态实体在单机及多进程集群间有序分发；字标 `kxed` 采用纯几何路径绘制，不依赖外部宿主字体。

品牌色直接对齐 Livecell 设计系统（`plugins/livecell/engine/assets/tokens.css`）的蓝色色阶：

| 色彩角色 | Hex 色值 | 对应 CSS Token |
| --- | --- | --- |
| 主色亮端 | `#228be6` | `--kxed-blue-6` |
| 品牌主色 | `#1971c2` | `--kxed-primary`（`--kxed-blue-8`） |
| 主色深端 | `#145594` | `--kxed-primary-hover` 深阶 |
| 浅底次级光面 | `#e7f5ff` -> `#a5d8ff` | `--kxed-blue-0` / `--kxed-blue-2` |
| 深色模式单标光面 | `#74c0fc` | `--kxed-blue-3` |
| 深色背景底面 | `#141414` | `--kxed-dark-9` |
| 浅色背景底面 | `#f8f9fa` | `--kxed-gray-0` |

## 物料速查表

### 1. 矢量标志与横竖组合（SVG）

| 文件 | 适用场景 |
| --- | --- |
| [logo-mark.svg](logo-mark.svg) | 圆角蓝底主标志，用于应用图标、组织头像与顶栏品牌位 |
| [logo-mark-glyph.svg](logo-mark-glyph.svg) / [logo-mark-glyph-dark.svg](logo-mark-glyph-dark.svg) | 无底框独立图形标志（分浅色背景版与深色背景版） |
| [logo-mark-mono.svg](logo-mark-mono.svg) | 单色 `currentColor` 图形标志，自动跟随文本颜色 |
| [logo-horizontal-light.svg](logo-horizontal-light.svg) / [logo-horizontal-dark.svg](logo-horizontal-dark.svg) | 图形 + `kxed` 字标横排组合（浅底 / 深底） |
| [logo-stacked-light.svg](logo-stacked-light.svg) / [logo-stacked-dark.svg](logo-stacked-dark.svg) | 图形 + `kxed` 字标竖排居中组合（浅底 / 深底） |

### 2. 横幅与社交分享卡片

| 文件 | 尺寸 | 适用场景 |
| --- | --- | --- |
| [banner-light.svg](banner-light.svg) / [banner-dark.svg](banner-dark.svg) | `1200×300` | GitHub README 与文档首页明暗自适应首屏横幅 |
| [og-image.svg](og-image.svg) / [og-image.png](og-image.png) | `1200×630` | 官网 Open Graph 与社交链接预览大图 |
| [social-preview.svg](social-preview.svg) / [social-preview.png](social-preview.png) | `1280×640` | GitHub 仓库 Social Preview 卡片 |

### 3. Web Favicon、PWA 与桌面端图标

`desktop/` 子目录与 `desktop/example/icons/` 保持字节级同步：

| 文件 | 尺寸或格式 | 适用场景 |
| --- | --- | --- |
| [favicon.svg](favicon.svg) / [favicon.ico](favicon.ico) | 矢量 / `16·32·48` | 现代浏览器明暗自适应标签图标与根路径传统图标 |
| [favicon-16x16.png](favicon-16x16.png) / [favicon-32x32.png](favicon-32x32.png) | `16×16` / `32×32` | 标准 PNG 标签页图标 |
| [apple-touch-icon.png](apple-touch-icon.png) | `180×180` | iOS / iPadOS 添加到主屏幕图标 |
| [icon-192.png](icon-192.png) / [icon-512.png](icon-512.png) / [icon-1024.png](icon-1024.png) | `192` / `512` / `1024` | PWA 清单与高分屏应用展示图标 |
| [icon-maskable-512.png](icon-maskable-512.png) / [site.webmanifest](site.webmanifest) | `512×512` / JSON | Android 80% 安全区自适应遮罩图标与 Web App Manifest |
| [desktop/icon.icns](desktop/icon.icns) / [desktop/icon.ico](desktop/icon.ico) | macOS / Windows | Tauri 原生安装包图标（符合 macOS HIG 边距与 Windows 7 档尺寸） |
| [desktop/icon.png](desktop/icon.png) / [desktop/32x32.png](desktop/32x32.png) / [desktop/128x128.png](desktop/128x128.png) / [desktop/128x128@2x.png](desktop/128x128@2x.png) | 多尺寸 PNG | Tauri Linux 与通用高分屏窗口图标 |
