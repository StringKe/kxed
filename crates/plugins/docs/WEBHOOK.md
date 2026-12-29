# 接收和投递 Webhook

[官方插件](README.md)

收到第三方回调时，先对原始请求体[验签和去重](#入站验签与去重)。向订阅方推送变更时，使用[签名投递队列](#出站签名与入队)。两个方向可独立接入。

| 需求 | 主包特性 | 接入点 |
| --- | --- | --- |
| 校验固定密钥、解析动态凭据或在进程内去重 | `webhook` | `verify_inbound_webhook`、`InboundWebhookVerifier` |
| 自己提供出站传输层和存储 | `webhook` | `SignedWebhookOutbox`、`WebhookTransport`、`WebhookOutboxStore` |
| 通过框架 HTTP 客户端发送 | `webhook-http` | 注册 `HttpClientPlugin`，用 `ctx.http()?` 构造 `HttpWebhookTransport` |
| 持久化待发记录或入站去重键 | `webhook-sql` 和对应数据库驱动 | `SqlWebhookOutboxStore` 与 `SqlInboundDedupeStore` 分开建表 |

## 入站验签与去重

固定凭据用 `InboundWebhookCredential::secret_header(header_name, secret)` 校验共享密钥头，或用 `InboundWebhookCredential::hmac(scheme, secret)` 校验签名。配置 `with_allowed_hosts` 后还会核对请求的 `Host`。列表为空时不做此项限制。

验签前保留原始请求头与字节。先反序列化再重新编码 JSON 可能改变签名输入。用 `verify_inbound_webhook(headers, body, &credential)` 校验，测试时可用 `verify_inbound_webhook_at` 指定校验时刻。

多个租户或订阅方共用路由时，实现 `InboundWebhookSecretResolver`。解析器接收包含路径、路径参数和请求头的 `InboundWebhookCtx`。根据订阅方选取对应凭据，再交给 `InboundWebhookVerifier`。

<!-- 不编译：应用提供凭据解析器、请求上下文和已校验来源的事件编号。 -->
```rust,ignore
use kxed::plugins::webhook::{
    InboundClaimOutcome, InboundWebhookVerifier, MemoryInboundDedupeStore,
};
use std::sync::Arc;

let verifier = InboundWebhookVerifier::new(resolver)
    .with_dedupe_store(Arc::new(MemoryInboundDedupeStore::new()));
match verifier.verify_and_claim(&ctx, &body, scope, event_id).await? {
    InboundClaimOutcome::Claimed => process_once().await?,
    InboundClaimOutcome::Duplicate => return Ok(()),
}
```

把校验器和存储建在应用启动阶段，同一进程的请求共享实例。`verify` 只解析凭据并验签。`verify_and_claim` 在验签后按 `(scope, event_id)` 领取事件。未装配去重存储时，验签通过的请求都会返回 `Claimed`。默认去重期 7 天，`with_dedupe_ttl` 最短 1 秒。

### 业务写入失败后还能重试吗

若先单独领取去重键，再执行业务写入，后一步失败时重试可能被当作重复事件。需要两者一起提交时，使用 SQL 存储。

1. 用 `inbound_dedupe_migrations(None)` 或 `SqlInboundDedupeStore::migrate` 创建默认表 `kxed_webhook_inbound_dedupe`。自定义表名时让迁移和领取使用相同名称。
2. 调用 `verifier.verify`，从通过校验的数据取得事件编号。在租户或订阅方范围内选定稳定的 `scope`。
3. 在业务事务中调用 `claim_inbound_dedupe_in_tx(&txn, table, scope, event_id, now_ms, expires_at_ms)`。传原生 SeaORM 事务引用和毫秒时间戳。只有 `Claimed` 才写业务记录。失败时一起回滚，重复请求按上游约定确认收到。

| 验签或存储失败 | 转为 `AppErr` 时的响应 |
| --- | --- |
| Host 不允许、凭据不存在 | 404 `webhook_host_denied` 或 `webhook_credential_not_found` |
| 签名不符或密钥头错误 | 401 `webhook_signature_rejected` |
| 去重存储故障 | 500 `webhook_inbound_failed` |

## 出站签名与入队

用 `WebhookSigner::new(secret)` 创建默认签名器，生成 `Kxed-Signature` 和 `Kxed-Timestamp`。其他签名方案用 `with_scheme`，已有签名器可以传给 `from_webhook`。给不同订阅方分配独立密钥。

`WebhookPlugin::new()` 发布 `WebhookCapability` 和 `Arc<dyn WebhookOutboxStore>` 状态。插件负责选择存储，应用还需用这个存储构建 `SignedWebhookOutbox`，并调用 `drain_once()` 或启动 `run(cancel)` 推进投递。

| 存储选择顺序 | 启动行为 |
| --- | --- |
| `with_store(store)` | 优先使用传入存储，跳过默认存储和自动迁移 |
| 开启 `webhook-sql` 且存在 SeaORM 连接 | 注册迁移并初始化默认表 `kxed_webhook_outbox`。可用 `with_table_prefix` 或 `with_tables` 调整 |
| 其余情况，包括已编译 SQL 但缺少连接 | 使用内存存储。重启会丢失记录，多个实例也不共享 |

需要持久化时，先核对数据库连接和实际待发记录。入站去重表另行建立。下面用现有存储演示一次入队和投递。

<!-- 不编译：应用提供存储实例、HTTP 上下文、目标地址、密钥和业务记录。 -->
```rust,ignore
use kxed::plugins::webhook::{
    HttpWebhookTransport, SignedWebhookOutbox, WebhookEnqueueRequest,
    WebhookOutboxStore, WebhookSigner,
};

let outbox = SignedWebhookOutbox::new(
    store,
    HttpWebhookTransport::new(ctx.http()?),
    WebhookSigner::new(&secret)?,
);
let request = WebhookEnqueueRequest::json(url, "order.shipped", &order)?
    .with_id(delivery_id)
    .with_partition_key(subscription_id);
let id = outbox.enqueue(request).await?;
let report = outbox.drain_once().await?;
let record = outbox.store().get(&id).await?;
```

`enqueue` 返回投递编号，仅表示记录已入队。未传 `with_id` 时自动生成。建议使用稳定、可作为 HTTP 头值的业务编号。重复入队可能返回存储错误，可先用 `get` 核对已有记录。`enqueue` 不接收外部业务事务，若业务要求原子提交，需在业务存储层安排同事务写入。

默认传输层限制公网目标。只对业务控制的内部回调或测试服务使用 `new_unrestricted`，它仍受传入客户端的全局设置约束。参见 [HTTP 客户端](HTTP-CLIENT.md#重定向与-ssrf)。

## 投递顺序与签名轮换

- `WebhookEnqueueRequest::new` 保存原始字节，`json` 先编码对象。发送时使用同一份载荷，默认内容类型为 `application/json`。投递编号写入 `Idempotency-Key`，非空事件名写入 `X-Kxed-Event`。
- 入队自动捕获 `request_id` 和 `traceparent`，也可显式覆盖。`with_header` 适合非敏感附加头。按名称识别的敏感头会脱敏并跳过发送。URL 和载荷需由应用控制内容，避免写入明文凭据。
- 通过 `with_signer_resolver` 在每次投递时选择签名器，解析不到特定签名器时使用默认签名器。通过 `with_authorizer` 在发送前复查授权。`Revoked` 直接进入死信，`Defer` 延后领取。
- 默认同批最多并发 8 条，`with_concurrency` 最低为 1。在一次领取的批次中，`with_partition_key` 相同的记录逐条发送。前一条需重试或暂缓时，调度器归还同组后续记录的租约。不同批次或实例间若需要严格有序，存储层也须约束领取顺序。

## 重试、死信和恢复

`WebhookBackoffPolicy` 默认每轮最多领取 32 条，每 5 秒轮询，入队会通知本地循环。可重试失败最多尝试 5 次，首次退避 1 秒，随后翻倍，上限 60 秒。`SqlWebhookOutboxStore` 默认租约为 30 秒，可用 `with_lease_duration` 调整。为整批请求的等待和回写留足时间。

`SignedWebhookOutbox` 每轮通过 `WebhookOutboxStore::delivery_batch` 取得本批的存储句柄。SQL 存储按本轮领取的租约回写。另一轮接管后，迟到的响应不能覆盖新结果，旧轮次会收到 `WebhookOutboxError::Store`。归还同组后续记录时也会跳过已被接管的记录。订阅方仍需按投递编号去重，两轮都可能发出 HTTP 请求。

自定义存储可以沿用默认实现。直接调用 SQL 存储的 `claim_due` 时，如果需要同样的保护，请先取 `delivery_batch()` 返回的句柄，用它领取一次，再通过它结算或归还。直接按编号回写的旧接口不携带领取轮次。

| 观察到的结果 | 处理方式 |
| --- | --- |
| HTTP 2xx，包括成功响应过大 | 标为 `Delivered`，避免因无法读取大响应再次发送 |
| 408、429、5xx 或可重试传输错误 | 重新安排投递。达到尝试上限后标为 `DeadLetter` |
| 未跟随的 3xx、其他 4xx、禁止的目标或非法请求 | 作为永久失败处理 |
| 自定义传输返回 `WebhookTransportError::uncertain` | 直接进入带 `[uncertain]` 的死信。先按投递编号核对远端结果 |

查看 `OutboxTickReport` 的 `claimed`、`delivered`、`retried`、`dead_lettered` 和 `uncertain` 判断本轮结果。再用 `store().get(&id)` 检查状态、下一次投递时间和尝试记录。长驻运行时传入取消令牌，在停机时取消并等待循环退出。SQL 实例可在租约过期后接管中断的投递。

[签名与重试测试](../src/webhook/tests.rs)、[多实例租约测试](../src/webhook/tests_sql/mod.rs)和[入站去重测试](../src/webhook/inbound/tests.rs)覆盖这些边界。[发货回调示例](../../../examples/webhook/README.md)演示用任务队列发送和核对签名，重试参数由示例单独配置。通用投递循环见 [Outbox](OUTBOX.md)。
