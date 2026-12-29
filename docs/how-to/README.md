# 操作指南

已知现象时先查[常见问题](../guide/troubleshooting.md)。要给项目增加一种能力，先从[特性表](../reference/CAPABILITIES.md)确认需要编译哪些模块。

| 要完成的事 | 操作步骤 |
| --- | --- |
| 从发布包升级到源码，核对旧配置和特性名 | [升级对照与回退条件](UPGRADING.md) |
| 升级后改 Fly 与 SDUI 页面代码 | [页面代码迁移](UPGRADING-PAGES.md) |
| 升级后核对应用自己的样式与脚本 | [样式与脚本迁移](UPGRADING-STYLES.md) |
| 让多个 Fly 后台共用登录、互相切换 | [单点登录与应用切换](FLY-SSO.md) |
| 让服务读取另一套配置 | [加载与覆盖](../guide/03-config.md) · [检查生效值](../reference/CONFIGURATION.md#配置预检) |
| 给接口加权限，检查拒绝结果 | [登录](../guide/07-auth.md) · [授权](../../crates/plugins/docs/AUTHZ.md) |
| 把内部 JSON-RPC 限制在回环地址 | [独立端口实测](../guide/32-jsonrpc-listener.md) · [绑定策略](../reference/HTTP.md#独立-http-监听) |
| 检查第三方登录、设备码或资源端令牌 | [外部身份](../../crates/plugins/docs/OAUTH.md) · [签发与验证](../../examples/oauth-provider/README.md) |
| 同步多站点权限并核对总台状态 | [清单、快照和重注册](../../crates/plugins/docs/AUTH-SYNC.md) |
| 判断超时的数据库事务能否重试 | [回滚确认](../../crates/plugins/docs/SEAORM.md#带超时的事务取消与回滚确认) |
| 把数据库变更随应用发布 | [执行迁移](../guide/06-migrations.md) |
| 让倒计时跨重启，防止回调重复处理 | [业务场景](COOKBOOK.md) |
| 测试请求和返回内容 | [集成测试](../reference/TESTING.md) · [快照测试](../guide/29-snapshot-tests.md) |
| 选择部署环境，检查就绪和下线 | [上线与值班](OPERATIONS.md) |
| 把单个进程扩到多个实例 | [扩容](SCALING.md) |
| 排查单次请求和页面渲染 | [慢请求记录](../../crates/plugins/docs/INSPECT.md) · [页面调试条](../../crates/plugins/docs/DEBUG-BAR.md) |
| 为移动端或桌面选择宿主 | [客户端](../../clients/README.md) · [版本分发](../../crates/plugins/docs/DELIVERY.md) |
| 在外部前端或小游戏工程安装和发布 `@kxed/*` 包 | [前端 npm 包接入与发布](NPM-PACKAGES.md) |
| 设计小游戏内 UI、按钮交互、转场动效与多语言艺术字渲染管线 | [小游戏 UI、动效与多语言文字渲染指南](GAME-UI-MOTION-TEXT.md) |
| 定位启动、连接或请求错误 | [按症状排错](../guide/troubleshooting.md) |

[文档首页](../README.md) · [完整示例](../../examples/README.md)
