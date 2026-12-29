# 标志、横幅与应用图标

在[物料表](#物料速查表)按用途选文件。浅色和深色背景分别使用对应的横幅。

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="banner-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="banner-light.svg">
    <img alt="kxed 品牌横幅" src="banner-light.svg" width="100%">
  </picture>
</p>

## 按使用位置选择文件

| 使用位置 | 首选文件 | 发布前检查 |
| --- | --- | --- |
| 文档、仓库首页 | [浅底横幅](banner-light.svg)和[深底横幅](banner-dark.svg) | 切换明暗模式，检查图形、字标和替代文字 |
| 后台和登录页 | [横排标志](logo-horizontal-light.svg)或[方形标志](logo-mark.svg) | 在侧栏展开、折叠和移动端抽屉中检查占用空间，见[布局画板](../design/README.md#布局画板目录) |
| 页面分享 | [网页预览](og-image.png)与[仓库预览](social-preview.png) | 按平台选比例，更新 SVG 后核对同名 PNG |
| 安装到主屏幕 | [站点清单](site.webmanifest)与清单引用的三张图标 | 当前清单从根路径读取图标。在子路径部署时同步核对 `start_url` 和图标地址 |

## 图形与色彩规范

图标按 `64×64` 网格绘制，斜边为 `45°`。字标使用路径，显示时无需安装字体。

配色与 [Livecell 颜色变量](../../crates/livecell/web/src/foundation/tokens.css)保持一致。

| 色彩角色 | Hex 色值 | 对应 CSS Token |
| --- | --- | --- |
| 主色亮端 | `#228be6` | `--kxed-blue-6`（浅色模式的 `--kxed-primary`） |
| 品牌主色 | `#1971c2` | `--kxed-blue-8`（深色模式的 `--kxed-primary`） |
| 主色深端 | `#145594` | 只用于标志图形，没有对应的颜色变量 |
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
| [logo-mark-mono.svg](logo-mark-mono.svg) | 单色 `currentColor` 图形标志，作为内联 SVG 使用时可跟随文本颜色 |
| [logo-horizontal-light.svg](logo-horizontal-light.svg) / [logo-horizontal-dark.svg](logo-horizontal-dark.svg) | 图形 + `kxed` 字标横排组合（浅底 / 深底） |
| [logo-stacked-light.svg](logo-stacked-light.svg) / [logo-stacked-dark.svg](logo-stacked-dark.svg) | 图形 + `kxed` 字标竖排居中组合（浅底 / 深底） |

### 2. 横幅与社交分享卡片

| 文件 | 尺寸 | 适用场景 |
| --- | --- | --- |
| [banner-light.svg](banner-light.svg) / [banner-dark.svg](banner-dark.svg) | `1200×300` | GitHub README 与文档首页明暗自适应首屏横幅 |
| [og-image.svg](og-image.svg) / [og-image.png](og-image.png) | `1200×630` | 官网 Open Graph 与社交链接预览大图 |
| [social-preview.svg](social-preview.svg) / [social-preview.png](social-preview.png) | `1280×640` | GitHub 仓库 Social Preview 卡片 |

### 3. Web Favicon、PWA 与桌面端图标

浏览器和 PWA 使用本目录中的文件。桌面端使用 `desktop/` 下对应平台的图标。

| 文件 | 尺寸或格式 | 适用场景 |
| --- | --- | --- |
| [favicon.svg](favicon.svg) / [favicon.ico](favicon.ico) | 矢量 / `16·32·48` | 现代浏览器明暗自适应标签图标与根路径传统图标 |
| [favicon-16x16.png](favicon-16x16.png) / [favicon-32x32.png](favicon-32x32.png) | `16×16` / `32×32` | 标准 PNG 标签页图标 |
| [apple-touch-icon.png](apple-touch-icon.png) | `180×180` | iOS / iPadOS 添加到主屏幕图标 |
| [icon-192.png](icon-192.png) / [icon-512.png](icon-512.png) / [icon-1024.png](icon-1024.png) | `192` / `512` / `1024` | PWA 清单与高分屏应用展示图标 |
| [icon-maskable-512.png](icon-maskable-512.png) / [site.webmanifest](site.webmanifest) | `512×512` / JSON | Android 80% 安全区自适应遮罩图标与 Web App Manifest |
| [desktop/icon.icns](desktop/icon.icns) / [desktop/icon.ico](desktop/icon.ico) | macOS / Windows | Tauri 原生安装包图标（符合 macOS HIG 边距与 Windows 7 档尺寸） |
| [desktop/icon.png](desktop/icon.png) / [desktop/32x32.png](desktop/32x32.png) / [desktop/128x128.png](desktop/128x128.png) / [desktop/128x128@2x.png](desktop/128x128@2x.png) | 多尺寸 PNG | Tauri Linux 与通用高分屏窗口图标 |
