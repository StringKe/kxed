# 管理店铺商品与订单

在四种后台布局间切换，尝试新增商品、调整库存、查看订单。服务每次启动都重置演示数据，请使用独立的测试库。

## 启动

在仓库根目录启动。默认数据库为 `/tmp/kxed-full-admin.sqlite`。

```bash
cargo run --locked -p kxed-example-full-admin
```

设置 `KXED_ENV=production` 时需另配数据库、密钥和可信代理。只在确实有受信任反向代理时使用下列策略。

```bash
export KXED_ENV=production
export KXED__SERVER__HTTP__BIND=0.0.0.0:8080
export KXED__DATABASE__URL='sqlite:///data/full-admin.sqlite?mode=rwc'
export KXED__APP__KEY="$(openssl rand -base64 64 | tr -d '\n')"
export KXED__SECURITY__TRUSTED_PROXY__POLICY=forwarded_headers
```

## 验证

打开[店铺后台](http://127.0.0.1:18083/)，用 `demo` 和本机演示密码 `kxed-demo-2026` 登录。切换布局，确认商品和订单数据保持一致。

测试验证各布局的页面告警、商品增删改查和库存流水。

```bash
cargo test --locked -p kxed-example-full-admin
```

## 源码

| 要看什么 | 文件 |
| --- | --- |
| 页面与后台 | [main.rs](src/main.rs) · [home.rs](src/home.rs) · [admin/](src/admin) · [shop/](src/shop) |
| 初始数据与权限 | [seed/](src/seed) · [db.rs](src/db.rs) · [roles.rs](src/roles.rs) · [media.rs](src/media.rs) |
| 页面与读写测试 | [tests/pages.rs](src/tests/pages.rs) · [tests/crud.rs](src/tests/crud.rs) |
