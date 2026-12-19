# 主包页面与站点示例

这些示例演示服务端渲染、按主机名挂载站点产物与分步骤发布流程。渲染示例先按各自说明构建前端产物，再从仓库根目录运行 Cargo 命令。示例名和所需特性由[主包清单](../Cargo.toml)声明。

| 想验证的行为 | 构建与运行 | Cargo 特性 | 观察结果 |
| --- | --- | --- | --- |
| WebAssembly 加载前后保留用户输入，加载失败仍可阅读 | [nsh 手记](nsh-ssr/README.md) | `nsh-ssr` | 打开 `/notes/42`，输入文字并选中一段，接管后核对内容、焦点和选区 |
| SolidJS 页面水合、服务端数据、离线访问和子应用权限 | [SolidJS 与 PWA](web-ssr-solid/README.md) | `web-ssr` | 在首页保存笔记并切换主题，刷新后核对笔记总数和首屏主题 |
| 发布流程逐步落库、外部写失败停住与续跑 | [发布流程](release-flow/main.rs) | `state-machine-sql`、`seaorm-sqlite` | `cargo run --locked -p kxed --features state-machine-sql,seaorm-sqlite --example release-flow` 输出停在失败步骤、续跑只重做失败步骤与第二执行者 `Busy` |
| 写入 DNS 记录并核验 CNAME 链 | [DNS 记录与核验](dns-records/README.md) | `dns`、`dns-verify` | `cargo run --locked -p kxed --features dns,dns-verify --example dns-records` 输出创建、幂等、冲突 `dns_conflict`、删除结果与 CNAME 核验 `Matched` |
| 按主机名从对象存储提供站点产物、替换占位并切换版本 | [站点挂载](site-mount/README.md) | `site-mount` | 带 `Host: demo.localhost` 访问首页、脚本和缺失路径，再调用 `/switch/v2` 核对新版本 |

服务默认监听 `127.0.0.1:8080`。并行验证时让手记使用默认地址，按其他示例将服务放在专用端口。SolidJS 示例的 Service Worker 激活时会清理同源旧缓存，避免和其他开发站点共用来源。

## 首屏或交互异常

1. **启动提示缺文件或校验失败**。核对 `NSH_SSR_DIR` 或 `WEB_SSR_DIR` 指向的站点目录。服务端包、构建标识和浏览器文件必须来自同一次构建，重新构建后一起更新。
2. **首屏正常但无法交互**。先确认浏览器脚本或 WebAssembly 请求成功，再按示例检查接管后的输入、主题或笔记。对外只提供站点的 `web/` 目录。
3. **改了监听地址**。手记的自动验证默认访问 8080。SolidJS 的外部来源若与监听地址不同，设置 `WEB_SSR_ORIGIN`。离线渲染检查不经过浏览器，无法验证 Cookie、缓存或交互。

[主包](../README.md) · [nsh 渲染配置](../../plugins/docs/NSH.md) · [SolidJS 渲染配置](../../plugins/docs/WEB-SSR.md) · [站点挂载配置](../../plugins/docs/SITE-MOUNT.md) · [DNS 记录](../../plugins/docs/DNS.md) · [独立应用示例](../../../examples/README.md)
