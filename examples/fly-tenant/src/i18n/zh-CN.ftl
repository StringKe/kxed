## 订单资源

order-label = 订单
order-plural-label = 订单
order-reference = 订单编号
order-title = 标题
order-amount = 金额
order-created-by = 创建人
order-tenant-total = 本租户订单
order-search-placeholder = 订单编号或标题
order-delete-selected = 删除所选
order-deleted-selected-notice = 已删除所选订单

## 发货台

order-board = 发货台
order-board-description = 实时同步本租户待发订单，发货与批量取消立即通知在线终端
order-shipping = 发货状态
order-shipped = 已发货
order-awaiting = 待发货
order-ship = 发货
order-shipped-notice = 订单已发货
order-cancel-selected = 取消所选
order-cancelled-notice = 所选订单已取消

## 输入框下的说明，上限与 orders/form.rs 的校验规则一致

order-reference-hint = 必填，最多 40 个字符，只能用字母、数字、短横线（-）和下划线（_）
order-title-hint = 必填，最多 120 个字符
order-amount-hint = 必填，0 到 1000000 之间的整数

## 服务端失败

order-amount-invalid = 请输入 0 到 1000000 之间的整数金额
order-not-found = 订单不存在，可能已被删除，请回到列表
order-id-invalid = 链接里的订单 ID 从 1 开始，请检查链接或回到列表
order-tenant-required = 订单只对业务租户的成员开放；请在账户页切换到你所属的业务租户
order-creator-only = 只有创建人或本租户管理员可以修改这张订单
order-reference-taken = 这个订单编号已被使用，请换一个编号
order-reference-changed = 订单编号同时被修改，请刷新后重新保存

## 订单下的明细

order-line-label = 订单明细
order-line-plural-label = 订单明细
order-line-item = 品名
order-line-quantity = 数量
order-line-quantity-hint = 必填，1 到 10000 之间的整数
order-line-quantity-invalid = 请输入 1 到 10000 之间的整数数量
order-line-not-found = 订单明细不存在，可能已被删除，请回到列表

## 品牌与侧栏分组

order-brand = 订单后台
ops-brand = 运维
nav-orders = 订单管理
nav-access = 成员与账户
nav-ops = 系统运行

## 运维 Panel 的租户目录

tenant-label = 租户
tenant-plural-label = 租户
tenant-id = 租户 ID
tenant-name = 名称

## 运维 Panel 的订单设置页

order-settings = 订单设置
order-settings-invoice-prefix = 发票号前缀
order-settings-invoice-prefix-help = 打印在订单发票编号之前
order-settings-payment-terms = 付款期限（天）
order-settings-payment-terms-help = 客户收到发票后付款的天数，0 到 365
order-settings-late-fee = 逾期费率（%）
order-settings-late-fee-help = 发票逾期时收取，0 到 100；留空表示不收
order-settings-tax-included = 金额含税
order-settings-tax-included-help = 录入的订单金额已经含税

## 后台首页

order-home = 概览
order-home-description = 本租户的全部订单，打开或刷新页面时读取
order-home-refresh = 刷新
order-summary = 本租户订单
order-count = 订单数
order-amount-total = 金额合计
order-mine = 我创建的
role-admin = 管理员
role-member = 成员
role-operator = 运维人员

## db seed 写入的欢迎站内信

welcome-title = 欢迎使用订单后台
welcome-body = 本租户的订单在「订单」菜单下

## 前端工作台页面

workbench = 工作台
workbench-description = 嵌在后台里的前端应用，用当前会话调用 procedure
workbench-greeting = 已进入工作台
workbench-open-full = 整屏打开
workbench-leave-full = 返回后台
