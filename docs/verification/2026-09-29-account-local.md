# 2026-09-29 本机 C1 账号长连接

`kxed-resident-orchestrator account` 在 `26229f7b` 上连续 10 次 PASS。50 次激活交接中，后继连上账号服务之后前任的心跳数全部为 0。N=3 下旧 owner 从 SIGSTOP 恢复后，10 次都在同一个 5ms 采样周期内关闭了旧连接。

同一场景在修复前的 `a4f85a55` 加本 harness 上 FAIL。旧 owner 恢复运行后，在后继接管之后又发出了 1 次心跳。业务每次写之前都调用了 `is_lost()`，仍然没能拦住。原因是租约到期不会立刻翻起 `OwnershipToken`，要等 watch loop 下一轮 tick 撤销归属。`fec1e0e2` 让 token 绑定冷激活时的租约代次，按时钟判定到期。

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | `26229f7b`（修复 `fec1e0e2`） |
| binary | `target/release/kxed-resident-orchestrator` SHA-256 `b218d2c35e1a554fa226ebf586dd134b365e680752345c86dc120097aac1c3a8`；`target/release/kxed-resident-node` SHA-256 `4033933e392d8bd8197e10de057631ce277c9c0aa7b94d8800dbbc79d436e744` |
| 放置 | local，同机回环；`lease_tick 100ms`、`lease_ttl 500ms`、`claim_grace 200ms`，开启 `fabric.psk` |
| 主机 | macOS 27.0，Apple M5 Max，18 核，128 GiB |

## 命令

```bash
cargo build --locked --release -p kxed-bench --bin kxed-resident-orchestrator --bin kxed-resident-node
for i in $(seq 1 10); do target/release/kxed-resident-orchestrator account; done
```

`2026-09-29T01:41:55Z` 开始，10 次退出码都是 0，每次输出 `ACCOUNT PASS`。

## 结果

| 项 | 10 次结果 |
| --- | --- |
| 交接总数 | 50（每次 N=1 两次、N=3 三次） |
| 后继 HELLO 之后前任的心跳数 | 全部为 0 |
| N=3 SIGCONT 后旧连接关闭 | 10 次都是 0ms（在 5ms 采样周期内） |
| N=3 SIGSTOP 后继连上账号服务的时刻 | 5,917 至 6,530ms |
| N=3 SIGKILL 后继连上账号服务的时刻 | 5,755 至 6,422ms |
| N=3 冻结期间旧连接与后继并存（`overlap_ms`） | 501 至 502ms，等于冻结时长 |
| N=3 其余交接的并存 | 0ms |
| 进程退出后残留连接 | 无 |

N=1 冻结 2s 超过 `lease_ttl`，恢复时实体按 Relocated 停用后重新激活，fence 变大，旧连接先关闭。SIGKILL 后跨过秒边界、以同一身份重启，新激活的 fence 更大，旧连接已由内核关闭。

后继连上约需 6s，由接管门控决定：前任联系不上时，要从确认离开起等满 4.6s 的离开保持期才放行，见 [BENCH 第 3.5 节](../BENCH.md#35-resident-多进程门禁)。冻结期间内核仍保持旧连接打开，框架无法关闭一个被冻结进程的 socket。外部系统要在新连接出现时淘汰旧连接的，按连接携带的 `fence()` 判定先后，见 [`RESIDENT.md`](../RESIDENT.md) 第 3.3 节。

## 回归

修复后同一 revision 上：

- `kxed-resident-orchestrator`（R0 至 R9）PASS。
- `cargo test --locked -p kxed-resident` 全部 PASS，含两条新增的租约用例。
- `cargo test --locked -p kxed --test residents` 18/18 PASS。
