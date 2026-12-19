# DNS 记录写入与核验

示例在进程内启动 mock Cloudflare HTTP 服务和本地 UDP DNS 服务器，用 `DnsRecordClient` 写入、更新、删除记录并演示他人记录冲突，用 `DnsVerifier` 逐跳核验 CNAME 链。全程只访问 `127.0.0.1`，不需要真实云凭据或外网。

## 运行示例

在仓库根目录执行：

```sh
cargo run --locked -p kxed --features dns,dns-verify --example dns-records
```

## 观察结果

| 步骤 | 预期输出 |
| --- | --- |
| 首次写入 `www.example.com`（owner `gw-websites:42`、`proxied`） | `首次写入: Created` |
| 重复写入相同记录 | `重复写入: Unchanged`，不发出写请求 |
| 写入已被他人标记的记录 `api.example.com` | `他人记录: dns_conflict: … (dns_conflict)`，原记录不变 |
| 删除自家记录后再删一次 | `删除自家记录: Deleted`，随后 `Absent` |
| 核验 `www.customer.example` → `edge.vendor.example` → `target.vendor.example` | `CNAME 核验: Matched，共 2 跳` 与 `A 记录核验: Matched` |
| 结束 | `示例完成：全部经本地 mock 服务验证。` |

[主包示例](../README.md) · [DNS 记录手册](../../../plugins/docs/DNS.md)
