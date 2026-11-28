# full-admin

演示全功能单店电商运营后台「星河数码旗舰店」：涵盖商品向导、树形类目、库存流水、代客下单、订单发货、客户优惠券与多维经营图表，并将同一套业务模块同时挂载到四种导航壳层上无缝切换。

## 核心看点

- **一套业务四套导航布局**：同一组 Resource 与自定义页面同时挂载在左侧栏（`/admin`）、顶部横栏（`/top`）、顶侧混合多标签栏（`/mix`）与紧凑图标栏（`/compact`）四个 `Panel` 上，顶栏一键原页切换。
- **完整电商履约链路**：支持三步向导发布商品、表格行内即时改价改预警、代客下单联动运费参数、订单发货抽屉与库存扣减防超卖保护。
- **开箱即用真实经营数据**：进程启动时自动迁移建表并按确定性随机种子生成近 90 天商品、客户、200 笔演进订单与出入库记录，所有仪表盘与环比图表均从 SQL 表实时聚合。
- **全量后台视觉与交互范式**：集中展示筛选表格、只读时间轴详情、面积/环形/柱状/仪表盘统计图、首次空态引导、操作结果页与 403/404/500 异常视图。

| 导航入口与核心路由 | 布局或业务要点 |
| --- | --- |
| `/admin`、`/top`、`/mix`、`/compact` | 侧栏宽版、顶栏定宽、混合二级导航加多标签栏、紧凑图标侧栏四种后台壳层 |
| `/`、`/analysis`（各布局前缀下） | 今日待办与库存预警工作台；支持 7 / 30 / 90 天切换的销售额、单量与客单价图表页 |
| `/products`、`/categories`、`/stock-moves`、`/quick-edit` | 三步商品向导、批量上下架、两级分类树、防负库存出入库流水与行内快编 |
| `/orders`、`/place-order`、`/customers`、`/coupons`、`/settings` | 物流时间轴与发货抽屉、代客下单、有单客户禁删保护、优惠券空态引导与分组店铺设置 |

## 本地运行

在仓库根目录一键启动，默认读写 `/tmp/kxed-full-admin.sqlite` 并监听 `127.0.0.1:18083`：

```bash
cargo run --locked -p kxed-example-full-admin
```

线上或容器环境注入 `KXED_ENV=production` 后不再读取本地演示密钥，改为显式传入数据库、64 字节 Base64 `app.key` 与受信任代理策略：

```bash
export KXED_ENV=production
export KXED__SERVER__HTTP__BIND=0.0.0.0:8080
export KXED__DATABASE__URL='sqlite:///data/full-admin.sqlite?mode=rwc'
export KXED__APP__KEY="$(openssl rand -base64 64 | tr -d '\n')"
export KXED__SECURITY__TRUSTED_PROXY__POLICY=forwarded_headers
```

## 验证请求

浏览器打开 `http://127.0.0.1:18083/` 选择任一布局入口，使用内置演示账号登录（用户名 `demo`，密码 `kxed-demo-2026`；每次重启服务都会自动重置演示数据，可任意增删改）。

运行自动化测试（自动登录巡检四种布局下的全部页面且断言零 `page_warnings`，并验证商品 CRUD 与库存流水业务约束）：

```bash
cargo test --locked -p kxed-example-full-admin
```

## 关键源码

| 文件或目录 | 职责 |
| --- | --- |
| [src/main.rs](src/main.rs)、[src/home.rs](src/home.rs) | 装配 `SecurityPlugin`、`LivecellPlugin`、`SeaOrmPlugin`、`FlyAccountPlugin`、启动重置钩子与布局选择首页 |
| [src/admin/](src/admin) | 四个布局 `Panel` 挂载、顶栏布局切换器（`layout_switch.rs`）、商品向导、经营分析页与组件总览页 |
| [src/shop/](src/shop) | 店铺领域服务层（商品管理、订单状态机、代客下单、库存扣减与经营指标聚合），界面层不直接拼接 SQL |
| [src/seed/](src/seed) | 确定性 90 天经营数据、类目商品、会员等级与订单状态演进生成器 |
| [src/db.rs](src/db.rs)、[src/roles.rs](src/roles.rs)、[src/media.rs](src/media.rs) | 数据库迁移锁、后台角色定义与商品演示图片路由 |
| [src/tests/pages.rs](src/tests/pages.rs)、[src/tests/crud.rs](src/tests/crud.rs) | 四布局全路由无告警巡检与商品/库存领域约束测试 |
