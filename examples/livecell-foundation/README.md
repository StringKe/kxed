# 验证 Livecell 的通知与页面切换

从页面 B 直接进入，触发通知后跳到页面 A。可继续试用表单、表格和文件上传。

## 启动

示例使用内存 SQLite，无需 Node.js 或外部数据库。

```bash
cargo run --locked -p kxed-example-livecell-foundation
```

## 验证

1. 新标签页打开[页面 B](http://127.0.0.1:18082/b)，点击「Ping」。应出现「from B」，约 5 秒后消失。
2. 重新打开页面 B，点击「Page A」。页面应切换，浏览器没有重新载入文档。

从[首页](http://127.0.0.1:18082/)进入其他页面。以下命令核对静态资源、页面令牌和表格查询参数。

```bash
curl --fail --silent --output /dev/null http://127.0.0.1:18082/_livecell/runtime.js
curl --fail --silent --output /dev/null http://127.0.0.1:18082/_livecell/style.css
curl --fail --silent http://127.0.0.1:18082/ | grep -o 'data-livecell-page="[0-9a-f]\{32\}"'
curl --fail --silent 'http://127.0.0.1:18082/users?users_sort=name&users_dir=desc&users_page=2&users_f_role=admin' \
  | grep -o 'data-livecell-page="[0-9a-f]\{32\}"'
```

运行组件和浏览器测试。扩展示例见[多实例](../livecell-cluster/README.md)与[自定义控件](../livecell-custom-field/README.md)。

```bash
cargo test --locked -p kxed-example-livecell-foundation
cargo xtask gate --only browser-regression
```

## 源码

| 要看什么 | 文件 |
| --- | --- |
| 入口与时钟 | [main.rs](src/main.rs) · [clock.rs](src/clock.rs) |
| 上传与存储 | [upload.rs](src/upload.rs) · [direct_storage/mod.rs](src/direct_storage/mod.rs) |
| 表单与用户 | [pages/contact.rs](src/pages/contact.rs) · [pages/form.rs](src/pages/form.rs) · [pages/users.rs](src/pages/users.rs) · [pages/plan.rs](src/pages/plan.rs) |
| 详情与编辑 | [pages/detail/mod.rs](src/pages/detail/mod.rs) · [pages/editors.rs](src/pages/editors.rs) · [pages/components.rs](src/pages/components.rs) |
| 交互和布局 | [pages/locked.rs](src/pages/locked.rs) · [pages/overlays/mod.rs](src/pages/overlays/mod.rs) · [pages/widgets/mod.rs](src/pages/widgets/mod.rs) · [pages/sizes.rs](src/pages/sizes.rs) |
| 后台与导出 | [admin/mod.rs](src/admin/mod.rs) · [notes/mod.rs](src/notes/mod.rs) · [notes/export.rs](src/notes/export.rs) |
