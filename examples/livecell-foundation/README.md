# 验证 Livecell 页面、表单与表格交互

先从页面 B 触发通知并切换到页面 A，再在同一服务里验证弹窗联动、运单查询和窄屏布局。

## 启动

示例使用内存 SQLite，无需 Node.js 或外部数据库。

```bash
cargo run --locked -p kxed-example-livecell-foundation
```

## 验证

1. 新标签页打开[页面 B](http://127.0.0.1:18082/b)，点击「Ping」。应出现「from B」，约 5 秒后消失。
2. 重新打开页面 B，点击「Page A」。页面应切换，浏览器没有重新载入文档。

### 表单与文件

在[首页](http://127.0.0.1:18082/)点「Relocate」。先填 `Note`，选择 `Country`，核对 `City` 的候选项与默认选中值。换一个国家，服务端应把城市改成新清单的最后一项，原备注保留。确认后显示 `Relocated`。回写逻辑见[页面事件](src/pages/mod.rs)，弹窗字段的命名规则见[确认弹窗](../../crates/livecell/docs/SDUI-FORMS.md#确认弹窗)。

`Avatar` 经应用中转，`Attachment` 直传示例存储。前者只演示令牌结构，后者按租户验签。接入实际存储时按[上传流程](../../crates/livecell/docs/LIVECELL.md#直传对象存储)配置校验、清理和跨域请求。

在[组件页](http://127.0.0.1:18082/components)找到「Locked attachments」。下载的 `contract.pdf` 应与[示例文件](assets/contract.pdf)一致。字段已禁用，不能上传、删除或调整顺序。

### 列表与布局

| 页面 | 如何验证 |
| --- | --- |
| [用户](http://127.0.0.1:18082/users) | 先按姓名排序，再在列设置中勾选默认收起的 `Team`。刷新后排序和可见列应保留 |
| [运单](http://127.0.0.1:18082/shipments) | 按条件查询，点查询区的「Refresh」。横向滚动检查固定操作列，向下滚动检查表头。打开详情后返回，核对原搜索条件 |
| [动作位置](http://127.0.0.1:18082/action-positions) | 对照行内、页头与批量操作条的按钮和图标。收窄窗口，确认菜单能打开、取消后焦点回到触发器 |
| [尺寸](http://127.0.0.1:18082/sizes) 与[主题](http://127.0.0.1:18082/theme) | 比较并排按钮与输入框的高度，切换主题后检查文字、边框和焦点 |
| [详情](http://127.0.0.1:18082/detail)、[编辑器](http://127.0.0.1:18082/editors)、[浮层](http://127.0.0.1:18082/overlays)、[指标](http://127.0.0.1:18082/widgets) | 从首页切入和直接打开各试一次，核对样式与脚本都可用 |

支持语言见 [i18n.toml](config/i18n.toml)。默认英文，也可用简体中文检查内置文案。示例中直接写入的英文标签仍按原文显示。

### 命令行检查

以下命令核对静态资源、页面令牌和表格查询参数。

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
| 运单与动作布局 | [shipments/](src/shipments/) · [action_positions/](src/action_positions/) |
| 后台与导出 | [admin/mod.rs](src/admin/mod.rs) · [notes/mod.rs](src/notes/mod.rs) · [notes/export.rs](src/notes/export.rs) |
