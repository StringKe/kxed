# CloudFront 多租户客户端

[官方插件](README.md)

`kxed_plugins::cloudfront` 管理 CloudFront 多租户分配下的租户：建租户、切换租户参数、停用并删除、查托管证书和连接组、清缓存。签名用 [`aws_sigv4`](DNS.md#用签名器调用其他-aws-api) 的 `AwsSigner`，不依赖 AWS SDK。

多租户分配本身、源站、缓存策略和 CloudFront Function 由基础设施创建，这里只管租户。它不是 Plugin，没有进程状态、配置段和生命周期。凭据由调用方在构造时传入，`Debug` 输出不含凭据。

## 快速接入

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = ["cloudfront"] }
```

主包从 `kxed::plugins::cloudfront` 导出，子包直接用 `kxed_plugins::cloudfront`。CloudFront 是全局服务，签名区域固定为 `us-east-1`。

<!-- 不编译：应用侧片段，依赖调用方上下文 -->
```rust,ignore
use kxed::plugins::aws_sigv4::AwsCredentials;
use kxed::plugins::cloudfront::{
    CloudFrontClient, ManagedCertificateRequest, TenantSpec, ValidationTokenHost,
};

let client = CloudFrontClient::new(AwsCredentials::new(access_key_id, secret_access_key))?;
let spec = TenantSpec::new(distribution_id, "site-42", ["lp.example.com"])
    .with_connection_group(connection_group_id)
    .with_parameter("website_code", "w42")
    .with_parameter("release_code", "d1001")
    .with_managed_certificate(ManagedCertificateRequest {
        primary_domain: "lp.example.com".into(),
        validation_token_host: ValidationTokenHost::CloudFront,
    })
    .with_tag("owner", "sites:d1001");
let (tenant, _etag) = client.create_tenant(&spec).await?;

// 切换版本：只改给出的参数，其余参数与域名原样保留，ETag 过期时自动重读重试
client.set_tenant_parameters(&tenant.id, &[("release_code", "d1002")]).await?;
let invalidation = client
    .create_tenant_invalidation(&tenant.id, &["/*".into()], "d1002")
    .await?;
client.wait_invalidation(&tenant.id, &invalidation.id, Duration::from_secs(600)).await?;
```

## 接口

| 方法 | 作用 |
| --- | --- |
| `create_tenant(&TenantSpec)` | 新建租户，返回租户与 `ETag`。`name` 创建后不能改；域名已被别的分配或租户占用时按 `allow_domain_takeover()` 决定是否接管，缺省拒绝 |
| `get_tenant(id)` | 按 ID、名称或 ARN 读取租户与 `ETag` |
| `get_tenant_by_domain(domain)` | 按域名查租户，没有时返回 `None` |
| `update_tenant(&current, &etag, &TenantUpdate)` | 按读到的租户整份提交，未设置的字段沿用当前值。`ETag` 过期时返回 `cloudfront_conflict`，`is_stale_etag()` 为真 |
| `modify_tenant(id, &TenantUpdate)` | 读最新版本再改，`ETag` 过期时重读重试最多 3 次 |
| `set_tenant_parameters(id, &[(name, value)])` | 只改给出的参数键，用于切换产物版本 |
| `delete_tenant(id, &etag)` | 删除已停用的租户，未停用时报 `ResourceNotDisabled` |
| `disable_and_delete_tenant(id, timeout)` | 先停用、等部署完成再删除；租户已不存在时直接返回 |
| `wait_tenant_deployed(id, timeout)` | 轮询到租户 `Deployed` |
| `list_tenants(&TenantFilter, marker, max_items)` | 列一页租户摘要（不含参数），按分配或连接组过滤，`next_marker` 翻页 |
| `list_all_tenants(&TenantFilter)` | 翻完全部页，用于数租户与清理孤儿租户 |
| `verify_dns_configuration(tenant, domain)` | 让 CloudFront 核验域名是否已指向连接组，`domain` 省略时核验租户全部域名 |
| `get_managed_certificate(tenant)` | 托管证书状态（`pending-validation`、`issued`、`failed` 等）与验证令牌 |
| `get_connection_group(id)` | 连接组与 `routing_endpoint`，DNS 记录指向这个地址 |
| `create_tenant_invalidation(tenant, paths, caller_reference)` | 清租户缓存，`caller_reference` 是幂等键，传部署号即可 |
| `get_tenant_invalidation`、`wait_invalidation` | 查询或轮询清缓存到 `Completed` |

限流（`Throttling`、HTTP 429）和 5xx 按指数退避自动重试，每个请求最多尝试 4 次。`wait_*` 的轮询间隔从 5 秒起，翻倍到 40 秒封顶，到期返回 `cloudfront_timeout`。`with_intervals(retry_base, poll_interval)` 可调这两个起点，`with_api_base_url` 用于本地替身服务。

## KeyValueStore

`CloudFrontKvsClient` 读写 CloudFront KeyValueStore 的键，供 CloudFront Function 在边缘读取（如整站下线开关）。它用 SigV4A 签名（服务 `cloudfront-keyvaluestore`，区域集 `*`），签名器 `AwsSigV4aSigner` 在 `aws-sigv4a` 特性里，`cloudfront` 已包含。请求发到 KVS ARN 里账号对应的 `https://<账号>.cloudfront-kvs.global.api.aws`。

<!-- 不编译：应用侧片段，依赖调用方上下文 -->
```rust,ignore
let kvs = CloudFrontKvsClient::new(AwsCredentials::new(access_key_id, secret_access_key))?;
kvs.put_key_latest(&kvs_arn, "offline:lp.example.com", "1").await?;   // 下线
kvs.delete_key_latest(&kvs_arn, "offline:lp.example.com").await?;     // 恢复，键已不存在也算成功
```

| 方法 | 作用 |
| --- | --- |
| `describe(arn)` | 当前 `ETag`、键数量与总大小 |
| `get_key(arn, key)` | 读一个键，不存在时返回 `None` |
| `list_keys(arn, next_token, max_results)` | 列一页键值，`next_token` 翻页 |
| `put_key(arn, key, value, &etag)`、`delete_key(arn, key, &etag)` | 带 `If-Match` 写或删，返回新 `ETag`；版本被别人推进时 `is_stale_etag()` 为真 |
| `put_key_latest(arn, key, value)`、`delete_key_latest(arn, key)` | 先取最新 `ETag` 再写或删，被抢先时重取一次 |
| `update_keys(arn, puts, deletes, &etag)`、`update_keys_latest(arn, puts, deletes)` | 单次 `UpdateKeys` 原子批量写删键，返回更新后的 `KvsDescription`；`_latest` 在 `ETag` 过期时自动重读重试最多 5 次 |

错误归类与租户客户端相同，`is_retryable()` 为真时已按退避重试过。IAM 需要 `cloudfront-keyvaluestore:DescribeKeyValueStore`、`GetKey`、`ListKeys`、`PutKey`、`DeleteKey`、`UpdateKeys`。

## 接入多租户分配时要注意

- 租户参数必须覆盖分配里标为必填的参数，否则创建返回 `cloudfront_invalid`。
- 托管证书用 `ValidationTokenHost::CloudFront` 时，域名要先指向连接组的 `routing_endpoint`，CloudFront 才能回应 HTTP 验证。用 `SelfHosted` 时，按 `validation_tokens` 把 `redirect_from` 重定向到 `redirect_to`。
- 托管证书签发（`is_issued()`）后不会自动用于 HTTPS：租户的 `certificate_arn` 仍为空时边缘握手失败。取 `get_managed_certificate` 返回的 `certificate_arn`，调 `modify_tenant(id, &TenantUpdate::default().certificate(arn))` 挂到租户，再等 `Deployed`。之后的改动沿用已挂证书；客户端只写 `Customizations.Certificate`，不管理 WebAcl 与地理限制。
- 改参数后租户状态回到 `InProgress`，边缘节点生效要等 `Deployed`；旧缓存另需清缓存。
- 一个租户最多 5 个域名。按域名计的租户费用见 CloudFront 价格页。

## 错误码

| 错误码 | 类别 | 触发条件 |
| --- | --- | --- |
| `cloudfront_invalid` | `Invalid` | 参数不合法、请求体过大或 SigV4 输入不合法 |
| `cloudfront_conflict` | `Conflict` | `ETag` 过期（`PreconditionFailed`）、域名已被占用（`CNAMEAlreadyExists`）、租户未停用（`ResourceNotDisabled`）、清缓存幂等键冲突 |
| `cloudfront_not_found` | `NotFound` | 租户、连接组或清缓存记录不存在 |
| `cloudfront_denied` | `Denied` | 凭据无效或权限不足 |
| `cloudfront_rate_limited` | `RateLimited` | 重试后仍被限流 |
| `cloudfront_unavailable` | `Unavailable` | 网络失败或 5xx，重试后仍失败 |
| `cloudfront_timeout` | `Timeout` | `wait_*` 在期限内没等到完成 |
| `cloudfront_failed` | `Failed` | 其他被拒绝的请求，或响应无法解析 |

`CloudFrontError::is_retryable()` 在限流、网络失败与 5xx 时为真，客户端内部已按它重试过，调用方据此决定是否把整步排到稍后。`aws_code()` 返回 AWS 原始错误码，`request_id()` 返回请求号，排查时交给 AWS 支持。错误信息不回显凭据。
