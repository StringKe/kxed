# 管理店铺商品与订单

在四种后台布局间切换，尝试新增商品、调整库存、查看订单。服务每次启动都重置演示数据，请使用独立的测试库。

从零搭建后台见 [Fly 教程](../../crates/livecell/docs/FLY-GUIDE.md)，接口见 [Fly 参考](../../crates/livecell/docs/FLY.md)，页面写法见[页面规范](../../crates/livecell/docs/FLY-DESIGN.md)。

## 启动

在仓库根目录启动。默认数据库为 `/tmp/kxed-full-admin.sqlite`。

```bash
cargo run --locked -p kxed-example-full-admin
```

### 在部署配置下演练

**启动时会清空演示店铺表，并创建或更新固定演示账户。** [ResetDemo](src/seed/mod.rs) 在启动时执行，切换环境不会关闭它。演练只用隔离测试库和本机监听地址。下列命令单独在演练终端中运行，避免变量影响其他示例。仅在有受信任反向代理且后端禁止外部直连时启用转发头策略。

```bash
demo_dir="$(mktemp -d)"
cp -R examples/full-admin/config "$demo_dir/config"
export KXED_CONFIG_DIR="$demo_dir/config"
mkdir -p "$KXED_CONFIG_DIR/environments/production"
printf '[trusted_proxy]\npolicy = "peer"\n' > "$KXED_CONFIG_DIR/environments/production/security.toml"
export KXED_ENV=production
export KXED__SERVER__HTTP__BIND=127.0.0.1:8080
export KXED__DATABASE__URL="sqlite://$demo_dir/full-admin.sqlite?mode=rwc"
export KXED__APP__KEY="$(openssl rand -base64 64 | tr -d '\n')"
# 仅在上述代理条件成立时启用
# export KXED__SECURITY__TRUSTED_PROXY__POLICY=forwarded_headers
cargo run --locked -p kxed-example-full-admin
```

示例只提供 `local` 环境。上面的命令在临时副本里创建 `production` 目录，避免显式选择不存在的环境导致加载失败。演练使用 `$demo_dir` 下的新数据库，监听端口改为 8080。停止服务后退出演练终端，再按默认配置验证登录。

## 验证

打开[店铺后台](http://127.0.0.1:18083/)，用 `demo` 和本机演示密码 `kxed-demo-2026` 登录。切换布局，确认商品和订单数据保持一致。

| 入口 | 布局差异 |
| --- | --- |
| `/admin` | 左侧导航，默认工作区 |
| `/top` | 横向导航，内容居中收窄 |
| `/mix` | 顶栏分组加侧栏，带标签页 |
| `/compact` | 侧栏默认收起，顶栏随页面滚动，内容铺满 |

在 `/admin/products` 新增一个名称容易识别的商品。到 `/top/products` 搜索并修改价格，再从 `/mix/products` 打开同一记录核对新值。最后在 `/compact/products` 只删除刚创建的商品，确认后回到第一种布局搜索，结果应已消失。四个入口共用同一份业务数据，布局配置见[面板注册](src/admin/mod.rs)。

侧栏「订单」条目显示待发货订单数。在两个标签页分别打开 `/admin/products` 和 `/admin/place-order`，在第二个标签页代客下单，第一个标签页的「订单」角标随即加一，并弹出带「查看」链接的提醒。发货或取消一笔已付款订单后，两个页面的角标同时减一，不弹提醒。实现见[角标注册](src/admin/mod.rs)与[订单信号](src/shop/orders/signal.rs)。

还可检查低库存设置、市场规则自定义页与带顶层标签页的优惠券表单。保存默认阈值后，新建商品表单应带入该值，编辑已有商品时保留该记录自己的阈值。在 `/admin/market-rules` 可切换销售市场（URL 同步 `?market=`）、修改配送税费规则触发字段校验与乐观锁保存、通过页头「立即刷新预览」重算下方落地价表。在 `/admin/coupons/create` 可查看顶层 `Tabs` 包裹 `Section` 的单层卡片表单。在 `/admin/products/create` 的「规格与库存」步骤输入规格编码，服务端查一次库：填已有编码 `P1001-01` 时条目下方提示它属于哪件商品；添加一个规格名为空的条目并填 `P9100-RED-XL`，规格名自动填成「RED / XL」，下方提示编码可用。提示不随表单保存，实现见 [sku_lookup.rs](src/admin/products/sku_lookup.rs)。测试验证各布局的页面告警、市场规则页、商品增删改查和库存流水。

```bash
cargo test --locked -p kxed-example-full-admin
```

## 源码

| 要看什么 | 文件 |
| --- | --- |
| 页面与后台 | [main.rs](src/main.rs) · [home.rs](src/home.rs) · [admin/](src/admin)（含 [market_rules.rs](src/admin/market_rules.rs)） · [shop/](src/shop) |
| 初始数据与权限 | [seed/](src/seed) · [db.rs](src/db.rs) · [roles.rs](src/roles.rs) · [media.rs](src/media.rs) |
| 页面与读写测试 | [tests/pages.rs](src/tests/pages.rs) · [tests/crud.rs](src/tests/crud.rs) |
