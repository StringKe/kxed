# DNS 记录写入与核验

[官方插件](README.md)

`kxed_plugins::dns` 在 Cloudflare、Route53 与阿里云 DNS 上建、改、删记录，并按对方 DNS 的实际解析结果核验主机名是否指向期望目标。另提供通用 AWS SigV4 签名器 `kxed_plugins::aws_sigv4`，可签任意 AWS 服务的请求。ACME DNS-01 的 Cloudflare 与 Route53 写入复用同一套实现。

这不是 Plugin。DNS 客户端没有进程状态和生命周期，也不需要配置段。凭据由调用方在构造时传入，不写入日志，`Debug` 输出脱敏。

## 快速接入

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = ["dns", "dns-verify"] }
```

- `dns`：记录写入、ACS3 签名与 `AwsSigner`。
- `dns-verify`：`DnsVerifier`（引入 `hickory-resolver`）。
- `aws-sigv4`：只签名器；`dns` 已包含。

主包从 `kxed::plugins::dns` 与 `kxed::plugins::aws_sigv4` 导出，子包直接从 `kxed_plugins::dns`、`kxed_plugins::aws_sigv4` 使用。最小可运行示例见 [`dns-records`](../../kxed/examples/dns-records/README.md)，全程只访问进程内 mock HTTP 与本地 UDP DNS 服务器。

<!-- 不编译：应用侧片段，依赖调用方上下文与真实类型 -->
```rust,ignore
use kxed::plugins::dns::{
    CloudflareConfig, DnsOwner, DnsRecordClient, DnsRecordData, DnsRecordSpec, DnsWriteOutcome,
};
use std::net::Ipv4Addr;

let client = DnsRecordClient::cloudflare(CloudflareConfig::new(api_token))?;
let owner = DnsOwner::new("sites:42")?;
let spec = DnsRecordSpec::new(
    "www.example.com",
    DnsRecordData::A(vec![Ipv4Addr::new(203, 0, 113, 7)]),
    owner.clone(),
)
.with_proxied(true);
match client.upsert(&spec).await? {
    DnsWriteOutcome::Created | DnsWriteOutcome::Updated | DnsWriteOutcome::Unchanged => {}
}
```

## 记录模型

`DnsRecordSpec` 描述一次收敛写入：

| 字段 | 方法 | 说明 |
| --- | --- | --- |
| `name` | `new` | 记录名，末尾点可有可无，大小写不敏感；支持通配符 `*.example.com` |
| `data` | `new` | `A(Vec<Ipv4Addr>)`、`Aaaa(Vec<Ipv6Addr>)`、`Cname(String)`、`Txt(Vec<String>)`、Route53 的 `Alias { record_type, alias }` |
| `owner` | `new` | 所有权标记，1 到 100 字节可打印 ASCII（不含空格） |
| `ttl` | `with_ttl` | `DnsTtl::Auto`（服务商默认）或 `DnsTtl::Seconds(n)`，`0` 被拒绝 |
| `proxied` | `with_proxied` | 仅 Cloudflare 的 A、AAAA、CNAME |
| `zone` | `in_zone` | 覆盖客户端默认托管区 |
| `conflict` | `with_conflict` | `Reject`（默认）或 `Coexist`（仅 TXT） |

`upsert` 让同名同类型记录集收敛到 `spec` 的值：没有则建（`Created`），属于本 owner 但值或 TTL 不同则改（`Updated`），完全一致则不发写请求（`Unchanged`）。同一 owner 重复写相同值是幂等的。多值的 A、AAAA、TXT 会整体对齐：缺失的值新增、多余的值删除、已有但属性不同的记录原地更新。

`delete(key, owner)` 按 `DnsRecordKey`（名字与类型）删除；`only_values` 非空时只删列出的值。记录不存在返回 `Absent`，删除生效返回 `Deleted`。`find_cname(name, zone)` 读取当前 CNAME 目标（小写、无结尾点），供 ACME 委托与排障使用。

## 所有权与冲突

只改动带调用方 owner 标记的自家记录。写入前先列出同名记录，再用下列规则判断：

- **同名同类型记录含他人记录**：包括没有标记或标记与本次 `owner` 不同，返回 `DnsError::Conflict`（错误码 `dns_conflict`），不覆盖、不删除、不发出任何写请求。
- **同名 CNAME 与其它类型互斥**：已有 CNAME 时写 A/AAAA/TXT，或已有 A/AAAA/TXT 时写 CNAME，返回 `dns_conflict`，即使原记录无标记。
- **`Coexist` 策略**：仅 TXT，用于 ACME 质询这类需要与他人共享同一名字的场景。写入只增补缺失的值，不改动他人的值；删除搭配 `only_values` 只移除列出的值，其余保留。

| 服务商 | owner 存放位置 |
| --- | --- |
| Cloudflare | 记录自带的 `comment` 字段，写入与校验都按 `comment == owner` |
| Route53 | 同名 TXT 旁证记录 `_owner-<类型>.<名字>`（例如 `_owner-a.www.example.com`，内容为 owner）；新建时与原记录在同一 `ChangeBatch` 内原子写入，删除时同批删除 |
| 阿里云 DNS | 记录的 `Remark` 字段：`AddDomainRecord` 后紧接 `UpdateDomainRecordRemark`，失败则回滚删除；`UpdateDomainRecord` 不携带 Remark，已有记录保持原标记 |

Route53 选旁证 TXT 的理由：Route53 的记录集没有注释字段，`ChangeResourceRecordSets` 的 `Comment` 只是变更历史备注，不随记录保存，也无法在读取记录时校验归属。旁证 TXT 与记录处在同一托管区，可以一次原子提交，也能直接用 `ListResourceRecordSets` 读到。

## 各服务商参数

### Cloudflare

<!-- 不编译：应用侧片段，依赖调用方上下文与真实类型 -->
```rust,ignore
let config = CloudflareConfig::new(api_token)
    .with_zone_id("zone-id")          // 可选，缺省时按记录名逐级 /zones?name= 查找
    .with_api_base_url("https://api.cloudflare.com/client/v4"); // 可选，默认官方地址；测试指向 mock
```

- `proxied = true` 时写入 `proxied: true` 且 `ttl = 1`（自动），忽略显式 TTL；TXT 不能开启代理。
- `proxied = false` 时按规格写 `proxied: false`；`DnsTtl::Auto` 写 `ttl = 1`，即 Cloudflare 的自动 TTL。
- 请求：`GET /zones?name=` 查区，`GET /zones/{zone}/dns_records?name=` 列记录，`POST` 新建，`PUT /zones/{zone}/dns_records/{id}` 更新，`DELETE` 删除（404 视为已删除）。
- 认证头为 `Authorization: Bearer <api_token>`。

### Route53

<!-- 不编译：应用侧片段，依赖调用方上下文与真实类型 -->
```rust,ignore
let config = Route53Config::new(AwsCredentials::new(access_key_id, secret_access_key))
    .with_region("us-east-1")
    .with_hosted_zone_id("Z_MAIN"); // 可选，缺省时用 ListHostedZonesByName 按记录名逐级查找
```

- 凭据可带 `with_session_token`；`Route53Config` 默认等到 `GetChange` 返回 `INSYNC` 才返回（`with_wait_in_sync(false)` 关闭），轮询间隔默认 2 秒、总超时 300 秒，测试可用 `with_change_poll_interval(Duration::ZERO)`。
- `DnsTtl::Auto` 写 300 秒。
- 别名记录（Alias）走 `DnsRecordData::Alias`，目标可以是 CloudFront 等 AWS 资源：

<!-- 不编译：应用侧片段，依赖调用方上下文与真实类型 -->
```rust,ignore
let alias = DnsRecordSpec::new(
    "cdn.example.com",
    DnsRecordData::Alias {
        record_type: DnsRecordType::A,
        alias: DnsAlias {
            target: "d111111abcdef8.cloudfront.net".into(),
            hosted_zone_id: "Z2FDTNDATAQYW2".into(), // CloudFront 固定托管区 ID
            evaluate_target_health: false,
        },
    },
    owner.clone(),
);
```

  别名记录写 `<AliasTarget><HostedZoneId>…</HostedZoneId><DNSName>…</DNSName><EvaluateTargetHealth>…</EvaluateTargetHealth></AliasTarget>`，不带 TTL 与 ResourceRecords；`record_type` 只能是 `A` 或 `AAAA`。
- 写操作先 `ListResourceRecordSets` 读取当前集合与旁证 TXT，再用 `ChangeResourceRecordSets` 以 `CREATE`（新建原记录，已存在会被服务端拒绝，竞态不会覆盖他人记录）、`UPSERT`（本 owner 更新）或 `DELETE`（必须提交与现有完全一致的 TTL 与值）提交；`ListHostedZonesByName` 优先公有区。
- 通配符名字在响应里是八进制转义 `\052`，读取时已还原。
- 无托管区返回 `dns_not_found`。

### 阿里云 DNS（AliDNS）

<!-- 不编译：应用侧片段，依赖调用方上下文与真实类型 -->
```rust,ignore
let config = AliDnsConfig::new(access_key_id, access_key_secret)
    .with_security_token(sts_token)   // 可选
    .with_domain("example.com");      // 可选，缺省时用 DescribeDomainInfo 逐级查找
```

- 接口版本 `2015-01-09`，默认端点 `https://alidns.aliyuncs.com`，用 `ACS3-HMAC-SHA256` 签名（`acs3_sign` 公开，`Acs3Request` 输入方法、主机、Action、Version、查询参数、UTC 时间、nonce 与空体 sha256）。
- 记录操作：`DescribeSubDomainRecords` 列记录（按 `SubDomain` 与 `DomainName`），`AddDomainRecord` 新建，`UpdateDomainRecord` 修改值或 TTL，`DeleteDomainRecord` 删除，`UpdateDomainRecordRemark` 写 owner；根域名写成 `RR = "@"`。
- `DnsTtl::Auto` 写 600 秒；A、AAAA、CNAME、TXT 都支持，不支持 `proxied` 与别名记录。
- 统一用 `POST` 并把 `Action`、`Version` 与全部参数放在查询串，`Content-Type` 不参与签名。

#### 待实名

以下环节依赖阿里云账号侧实名状态，本能力不代做也无法自动检测，未完成时接口拒绝或公网解析不生效，需要调用方在部署前自行确认：

- 域名注册实名认证： `.cn`、`.com` 等域名未实名会被服务商暂停解析，`AddDomainRecord` 之后公网查不到记录。
- 托管域名归属校验：域名须在当前账号的云解析 DNS 下，否则 `DescribeDomainInfo` 返回 `InvalidDomainName.NoExist`，表现为 `dns_not_found`。
- 网站对外提供访问前的 ICP 备案：云解析写入本身不校验备案，但备案未通过时国内访问会被阻断。
- 云解析 DNS 高级线路、权重与负载均衡等付费功能需要购买相应实例，本实现只写默认 `Line`。

## 错误码

| 错误码 | 变体 | 触发条件 |
| --- | --- | --- |
| `dns_invalid` | `Invalid` | 名称、值、TTL、owner 标记或参数组合不合法，或 SigV4 输入不合法 |
| `dns_conflict` | `Conflict` | 同名记录不属于本 owner，或 CNAME 与其它类型互斥，或服务端报告重复 |
| `dns_not_found` | `NotFound` | 找不到托管区或域名 |
| `dns_unsupported` | `Unsupported` | 服务商不支持该形态（如 Cloudflare 写别名、Route53 或阿里云传 `proxied`） |
| `dns_denied` | `Denied` | 凭据无效或权限不足（HTTP 401/403、阿里云 `Forbidden.*` 等） |
| `dns_unavailable` | `Unavailable` | 网络失败、限流或服务端 5xx |
| `dns_failed` | `Failed` | 服务商拒绝请求或响应无法解析 |
| `dns_timeout` | `Timeout` | Route53 变更在期限内未达 `INSYNC` |

错误信息不回显凭据。`DnsError::code()` 返回上表稳定的错误码字符串。

## 对方 DNS 核验

`DnsVerifier` 从给定上游 DNS 服务器逐跳解析 CNAME 链，不读系统 `/etc/resolv.conf` 与 hosts 文件，也不保留解析缓存；同一 `DnsVerifier` 连续核验会重新查询上游。

<!-- 不编译：应用侧片段，依赖调用方上下文与真实类型 -->
```rust,ignore
let verifier = DnsVerifier::new(
    DnsVerifyOptions::default()
        .with_upstreams(vec![upstream])   // 缺省 1.1.1.1 与 8.8.8.8 的 53 端口；测试指向本地 DNS
        .with_max_hops(8)                 // 缺省 8
        .with_timeout(Duration::from_secs(3))
        .with_attempts(2),
)?;
let report = verifier
    .verify("www.customer.example", &DnsVerifyTarget::Cname("d111.cloudfront.net".into()))
    .await?;
```

- `DnsVerifyTarget::Cname(name)`：链上某一跳的 CNAME 目标等于期望名即通过；走到末端仍没出现即 `Mismatch`。
- `DnsVerifyTarget::Addresses(set)`：链路走完后查末端的 A、AAAA，结果非空且全部落在集合内才通过；末端无地址为 `NoRecords`，有集合外的地址为 `Mismatch`。
- `DnsVerifyReport` 包含 `hostname`、逐跳 `hops`（每跳名字与 `DnsHopResult`：`Cname`、`Addresses`、`NoRecords`、`NxDomain`）、`addresses` 与 `verdict`（`Matched`、`Mismatch`、`Loop`、`TooManyHops`、`NxDomain`、`NoRecords`、`ResolverFailed`）。
- 链路上再次出现已访问的名字记为 `Loop`；达到 `max_hops` 仍有下一跳记为 `TooManyHops`（`hops` 保留已走的跳数）。
- 上游超时或异常返回 `ResolverFailed`，结论不可判定，消息不含任何凭据。

## ACME DNS-01

`tls-acme` 的 Cloudflare 与 `tls-acme-route53` 的 Route53 写入直接调用 `DnsRecordClient`：质询 TXT 以 `Coexist` 策略和固定 owner `kxed-acme` 写入，清理时只用 `only_values` 删除本次写入的值，保留同一名字下他人的 TXT。Route53 的跨区 CNAME 委托与成环检测用 `find_cname` 逐跳跟随。

## 用签名器调用其他 AWS API

`aws_sigv4` 对任意 AWS 服务计算 AWS Signature Version 4。只调用少量接口、不想引入 AWS SDK 时用它，例如 CloudFront 这类 REST+XML 服务。管理 CloudFront 多租户分配下的租户时，直接用内置的 [CloudFront 客户端](CLOUDFRONT.md)。

<!-- 不编译：应用侧片段，依赖调用方上下文与真实类型 -->
```rust,ignore
use kxed::plugins::aws_sigv4::{AwsCredentials, AwsSigV4Body, AwsSigV4Request, AwsSigner};

let signer = AwsSigner::new(
    AwsCredentials::new(access_key_id, secret_access_key), // 可 .with_session_token(..)
    "us-east-1",   // CloudFront、Route53、IAM 的全局端点都用 us-east-1
    "cloudfront",  // 签名服务名
);
// 便捷入口：直接得到带签名头与请求体的 reqwest 请求
let response = signer
    .request(
        &reqwest::Client::new(),
        reqwest::Method::POST,
        &format!("https://cloudfront.amazonaws.com/2020-05-31/distribution/{distribution_id}/invalidation"),
        &[("content-type", "application/xml")],
        br#"<InvalidationBatch><Paths><Quantity>1</Quantity><Items><Path>/*</Path></Items></Paths><CallerReference>clear-20261219</CallerReference></InvalidationBatch>"#.to_vec(),
    )?
    .send()
    .await?;
```

只需要签名头时调用自由函数 `sign(&AwsSigV4Request { method, url, headers, body }, AwsSigV4Scope { region, service }, &credentials, unix_secs, AwsSigV4Options::default())`：

- `headers` 是调用方自己会发送的头（如 `content-type`），与 `host`、`x-amz-date`、`x-amz-content-sha256`、可选的 `x-amz-security-token` 一起按名排序参与签名；结果里 `header_pairs()` 给出要附加的头。
- `body` 取 `AwsSigV4Body::Bytes`、`AwsSigV4Body::Sha256Hex`（调用方已算好摘要，适合大对象）或 `AwsSigV4Body::Unsigned`（S3 over HTTPS 接受）。
- `headers` 里不能自带 `authorization`、`x-amz-date`、`x-amz-content-sha256` 或 `x-amz-security-token`，签名器负责这些头。
- `AwsSigV4Options { content_sha256_header: false }` 可关闭 `x-amz-content-sha256` 头（官方测试向量里不带该头的场景）。
- 已知限制：仅按单段路径与主机端口处理，不折叠 `..` 路径段；不实现 S3 分片上传与预签名 URL（query 鉴权）。

签名器只负责签名。用 CloudFront API 时应用还需要自己处理：

1. XML 序列化与解析：请求体（如 `InvalidationBatch`）按 CloudFront 的 REST+XML 结构生成，响应 XML 自行反序列化。
2. 版本化读-改-写：`GetDistribution` 返回 `ETag` 与完整 XML 配置，`UpdateDistribution` 必须带 `If-Match: <ETag>`，并把整份 `DistributionConfig` 原样回传，只改目标字段；更新后 ETag 变化。
3. 分页：`ListDistributions`、`ListDistributionTenants` 等按 `Marker`/`NextMarker` 循环直到没有下一页。
4. 重试与限流：对 429、5xx 与 `Throttling` 错误码做退避重试，并处理 CloudFront 的最终一致性（新租户、新分发短时间未就绪）。
5. 字段默认值与校验：`Quantity`/`Items` 成对出现、证书 ARN 与连接组的区域和账号归属、别名与证书的匹配由调用方校验。
6. 凭据来源与轮换：`AwsCredentials` 只接受显式值或 `from_env()`，STS 轮换由应用自行刷新后重建 `AwsSigner`。

## 签名与写入测试证据

- `aws_sigv4` 集成测试使用 AWS 官方 `aws-sig-v4-test-suite` 向量（`get-vanilla`、`get-vanilla-query-order-key-case`、`get-vanilla-with-session-token`、`post-header-key-sort`、`post-x-www-form-urlencoded`）。
- `dns_records` 集成测试对本地 mock 服务验证三家建改删、owner 标记、他人记录冲突不动、幂等、Route53 别名与 `INSYNC` 等待、Cloudflare `proxied`/TTL、阿里云 ACS3 官方示例签名与 Remark 回滚。
- `dns_verify` 集成测试对本地 UDP DNS 服务器验证 CNAME 链成功、指错、成环、超跳数、NXDOMAIN、地址集合与不缓存。
