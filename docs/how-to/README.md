# 操作指南

| 要完成的事 | 操作步骤 |
| --- | --- |
| 让服务读取另一套配置 | [加载与覆盖](../guide/03-config.md) · [检查生效值](../reference/CONFIGURATION.md#配置预检) |
| 给接口加权限，检查拒绝结果 | [登录](../guide/07-auth.md) · [授权](../../crates/plugins/docs/AUTHZ.md) |
| 把数据库变更随应用发布 | [执行迁移](../guide/06-migrations.md) |
| 让倒计时跨重启，防止回调重复处理 | [业务场景](COOKBOOK.md) |
| 测试请求和返回内容 | [集成测试](../../crates/kxed/src/testing/README.md) · [快照测试](../guide/29-snapshot-tests.md) |
| 选择部署环境，检查就绪和下线 | [上线与值班](OPERATIONS.md) |
| 把单个进程扩到多个实例 | [扩容](SCALING.md) |
| 在外部前端或小游戏工程安装和发布 `@kxed/*` 包 | [前端 npm 包接入与发布](NPM-PACKAGES.md) |
| 设计小游戏内 UI、按钮交互、转场动效与多语言艺术字渲染管线 | [小游戏 UI、动效与多语言文字渲染指南](GAME-UI-MOTION-TEXT.md) |
| 定位启动、连接或请求错误 | [按症状排错](../guide/troubleshooting.md) |

[文档首页](../README.md) · [完整示例](../../examples/README.md)
