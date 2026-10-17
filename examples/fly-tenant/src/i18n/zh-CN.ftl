## 订单资源

order-label = 订单
order-plural-label = 订单
order-reference = 订单编号
order-title = 标题
order-amount = 金额
order-created-by = 创建人
order-tenant-total = 本租户订单

## 输入框下的说明，上限与 orders/form.rs 的校验规则一致

order-reference-hint = 必填，最多 40 个字符，只能用字母、数字、短横线（-）和下划线（_）
order-title-hint = 必填，最多 120 个字符
order-amount-hint = 必填，0 到 1000000 之间的整数

## 服务端失败

order-reference-invalid = 订单编号最多 40 个字符，只能用字母、数字、短横线和下划线
order-title-invalid = 请输入标题，最多 120 个字符
order-amount-invalid = 请输入 0 到 1000000 之间的整数金额
order-not-found = 订单不存在，可能已被删除，请回到列表
order-tenant-required = 请先在账户页选择你所属的租户
order-creator-only = 只有创建人或本租户管理员可以修改这张订单
order-reference-taken = 这个订单编号已被使用，请换一个编号
order-reference-changed = 订单编号同时被修改，请刷新后重新保存

## 顶栏

order-brand = 订单后台
order-tools-account = 账户与租户
order-tools-sign-out = 退出登录
order-tools-tenant = 租户：{ $tenant }

## 后台首页

order-home-hint = 在左侧导航打开订单列表，查看和新建本租户的订单。
