# kxed 意图对照

[参考手册](README.md)

动手前先查本表，没有的再读 skill `kxed-fly-development`（界面）或 `kxed-backend-development`（后端）。kxed 没有的回馈框架，不在应用里自写。
路径相对锁定版 kxed 检出。`SDUI*`、`FLY.md` 在 `crates/livecell/docs/`，`TASK.md` 在 `crates/runtime/docs/`，其余在 `crates/plugins/docs/`。

| 意图 | 用什么 | 细节 |
| --- | --- | --- |
| 表格 table、概览小表 | `Table::static_rows`、`fly::TableWidget` | SDUI-TABLES.md |
| 单表增删改查 CRUD | `#[derive(FlyResource)]` | FLY.md |
| 自定义页、布局 flex、窄屏溢出 | `fly::PageBody`、`fly::PageGrid`、`fly::FlyTable` | FLY.md |
| 页面自动刷新、版本历史 | `fly::RefreshPolicy`、`fly::VersionHistoryPanel` | FLY.md |
| 统计卡 KPI | `sdui::StatWidget`，默认整行 | SDUI-CHARTS.md |
| 数量、时间、时区 | `sdui::NumberColumn`、`DateColumn::viewer_time_zone` | SDUI-TABLES.md |
| 金额列、金额输入 money | `sdui::MoneyColumn`、`sdui::MoneyInput` | SDUI-FIELDS.md |
| 金额转文本、6 位小数 | `money::format_minor_grouped_i64` | SDUI-DISPLAY.md |
| 两行单元格、灰色说明 | `TextColumn::description_below` | SDUI-TABLES.md |
| 整行进详情、链接 | `Table::record_url`、`TextColumn::url` | SDUI-TABLES.md |
| 复制 copy、ID、域名 | `TextColumn::copyable`、`sdui::CopyButton` | SDUI-DISPLAY.md |
| 二维码 QR、本地 SVG | `sdui::QrCode`、`sdui::render_qr_svg` | SDUI-DISPLAY.md |
| 单元格徽标、拼 HTML | `TextColumn::html_with` | 界面 skill |
| 灰色小字 dimmed、提示条 alert | `sdui::TextBlock`、`sdui::Alert` | 界面 skill |
| 弹窗宽度、列明细 modal | `Action::modal_size`、`sdui::RepeatableEntry` | 界面 skill |
| 筛选表单、页签 tabs | `Table::filter_bar`、`Table::filter_tabs` | SDUI-TABLES.md |
| 整页 HTML、编辑器、试玩页 iframe | `fly::FrontendPage` | FLY.md |
| 会员账号、游客、注销 | `identity::IdentityPlugin` | IDENTITY.md |
| 事务、死锁重放 retry | `AppCtxDatabase::transaction` | SEAORM.md |
| 退避重试 backoff | `error::CallRetry` | 后端 skill |
| 分布式锁、续期、内存锁 | `Cache::try_lock`、`CacheLock::spawn_renewal` | CACHE.md |
| 缓存、计数、冷却、排行榜 | `AppCtxCache::cache`、`Cache::try_cooldown`、`Cache::sorted` | CACHE.md |
| 租约 lease、heartbeat | `seaorm::WorkerLease`、`SlotLeasePool::maintain_until_lost` | SEAORM.md、REDIS.md |
| 定时 cron、多实例单跑 | `App::cron` 加持久存储 | TASK.md |
| 后台任务 job、互斥、去重 | `#[task]` 的 `exclusive`、`unique`；`AppCtxTasks::submit` | TASK.md |
| 多步流程 saga、失败续跑 | `state_machine::Flow` | STATE-MACHINE.md |
| 出站 HTTP、reqwest、SSRF | `AppCtxHttp::http`、`HttpClient::only_public_targets` | HTTP-CLIENT.md |
| 跨应用委托、资产归属校验 | `MeshPeerClient::on_behalf_of`、`MeshCaller::resolve_scope` | MESH.md |
| 幂等 Idempotency-Key 防重 | `cache::IdempotencyLayer` | CACHE.md |
| 限流 rate limit | `AppCtxRateLimiter::rate_limiter` | HTTP-SECURITY.md |
| S3、对象存储、上传 | `AppCtxObjectStore::object_store` | OBJECT-STORE.md |
| JSON-RPC 客户端 | `jsonrpc::JsonRpcClient` | RPC-JSONRPC.md |
| 字段加密 | `AppCtxCrypto::crypto` | 后端 skill |
| HMAC、SHA-256、验签 | `utils::crypto::hmac_sha256_hex` | 后端 skill |
| 配置、env::var | `AppCtx::config` | 后端 skill |
| 错误信封 json_error | `AppErr::with_code` | 后端 skill |
| 指标 metrics | `kxed::metrics` | 后端 skill |
| 审计列、软删 deleted_at | `#[kxed::audit]`、`audit::soft_delete` | SEAORM.md |
