# 升级、备份与恢复

升级前保存上一版二进制或镜像摘要、配置、密钥引用和数据快照。先检查[版本兼容性](#回退到上一版-binary)。恢复数据库会重放部分任务，提前确认业务去重方式。

## 不能滚动的升级

以下两种变更都要先摘流、排空任务、将旧实例全部停到 0，再启动新版本。

| 变更 | 混跑的症状 |
| --- | --- |
| [Fabric](../crates/runtime/docs/FABRIC-TRANSPORT.md#wire-golden) 的 `HELLO_VERSION` 变化 | 新旧进程无法建立会话，出现 `KxedFabricHelloVersionMismatched` |
| Task 的 `ENVELOPE_FORMAT` 变化 | `GET /readyz` 可返回 200，但旧进程无法执行新格式任务，反复释放租约 |

新版本能读前一个信封格式。跨越多个版本时，用 `task list --foreign-format` 盘点遗留项。只有在没有可执行它们的节点，且业务确认放弃这批任务后，才执行 `task cancel --foreign-format --force`。

本机用 `cargo xtask upgrade-mix run --base <rev>` 在 Docker 验证两个版本能否混跑。集群步骤见 [Kubernetes 升级](k8s/README.md#副本数hpa-与滚动)。

## 停机前保留恢复依据

- 记下镜像摘要或二进制校验和、配置来源、数据快照位置和当前迁移版本。恢复演练先用独立的数据库和命名空间，避免临时进程领取正式任务。
- 保存后端任务、Cron 暂停状态、待发通知和未确认业务流水的基线。对执行节点逐台检查[排空结果](../docs/how-to/OPERATIONS.md#任务排空与恢复)。取消发布时，仍在运行的旧节点需要主动恢复领取。
- 单独记录已经送达第三方、但本地尚未确认的请求。恢复快照可能使这些记录重新进入待发队列。先按业务唯一键核对下游，再开放发送。

## 备份范围

按应用配置核对实际表名、前缀与命名空间。要恢复同一笔业务操作，业务表与关联的任务、通知和索引同步记录须取同一时间点。

| 数据 | 保存内容 | 恢复时注意 |
| --- | --- | --- |
| SQL 任务、Cron、MapReduce | `kxed_task_records`、`kxed_cron_schedules`、`kxed_cron_occurrences`、`kxed_task_graphs`、`kxed_task_graph_children` 和 `kxed_task_control` | 保持原 `namespace`，参见 [SQL 存储](../crates/runtime/docs/TASK-STORAGE.md) |
| [Redis 或 Valkey 任务](../crates/runtime/docs/TASK-REDIS.md) | 用 RDB 或 AOF 保存 `kxed:task:{<namespace>}:` 下全部键 | 缺 `:format` 可能报 `CorruptRecord`，不要只还原任务正文 |
| 搜索同步 | `kxed_search_outbox`、`kxed_search_dead_letter`、`kxed_search_import_progress` | 丢失后要重建索引 |
| 站内信与推送 | `kxed_notifications`、`kxed_notify_outbox`、`kxed_notify_dead_letter` | 包括待发送项与死信 |
| SQL 认证 | 默认 `kxed_auth_records`、`kxed_auth_subjects` | 与账户、凭据和恢复码一起备份，恢复后检查撤销状态 |
| 统一身份（`IdentityPlugin`） | `<前缀>_users`、`<前缀>_user_identities`、`<前缀>_user_credentials`、`<前缀>_user_sessions` 及应用扩展的 `<前缀>_user_profiles` | Fly 默认账户服务（`FlyIdentityService`）复用这四张表；表前缀按 `identity.table_prefix` 核对，详见[统一身份](../crates/plugins/docs/IDENTITY.md) |
| 旧版 Fly 账户 | [`AccountTables`](../crates/livecell/src/fly/seaorm/account/tables/mod.rs) 指定的用户、租户、成员、登录限制、恢复码五张表 | 表名由应用指定。自建 `AccountService` 按应用模型备份 |
| 会话与缓存 | SQL 默认使用 `kxed_session_records`，设备租约用 `kxed_session_leases`。Redis 依插件配置 | 允许用户重新登录与缓存冷启动时可以舍弃 |

### SQLite 在线快照

在宿主机的本地磁盘上找到实际数据库文件，确认 `/backup` 可写。容器内数据目录通常是 `/var/lib/kxed`，运行镜像不含 `sqlite3`。不要只复制主文件，已提交内容可能仍在 `-wal` 中。

两种命令选一。常用 `.backup` 按页复制，写入频繁时用 `VACUUM INTO` 生成紧凑快照，目标路径必须不存在。

```bash
sqlite3 kxed-tasks.sqlite ".backup /backup/kxed-tasks-$(date +%Y%m%d%H%M%S).sqlite"
sqlite3 kxed-tasks.sqlite "VACUUM INTO '/backup/kxed-tasks-$(date +%Y%m%d%H%M%S).sqlite'"
```

快照是独立文件。不要对网络文件系统上的 WAL 库运行这些操作。

## 恢复

1. 摘除流量并停止全部实例。Kubernetes 将所有 Deployment 缩至 0 并等待 Pod 退出，EC2 在每台主机执行 `systemctl stop kxed`。确认没有进程继续领取任务。
2. 另存当前数据库。恢复 SQLite 时将原文件连同 `-wal`、`-shm` 一起移离目标目录，再放回单文件快照。
3. 将业务库和关联存储恢复到同一时间点。复用原来的 `tasks.storage.namespace`、表名和密钥。
4. 先运行 `config check`，再启动服务。确认内网 `/readyz` 返回 200，并用 `task list` 核对已恢复的任务。记录为空时先核对命名空间和连接地址。
5. 检查下表中的重放行为，再恢复流量。

| 组件 | 检查内容 |
| --- | --- |
| Task | 快照后完成的任务可能在租约过期后重跑，用业务幂等键核对副作用 |
| Cron | 默认 `Latest` 只补最近一次。`CatchUp` 每轮最多补 32 次，`Skip` 跳过超过 `tasks.cron.misfire_grace` 的计划。见[停机积压](../docs/guide/11-cron.md#停机积压与重叠) |
| Resident | 下次调用时 `activate` 重新读取业务存储，写回仍须校验 fence |

### 验证恢复结果

至少选一条恢复前存在的业务记录、一个已结束的任务和一个仍待处理的任务。核对旧记录能读、已完成的副作用没有重复、待处理任务能被正确实例领取。对于暂停的 Cron，确认暂停状态和下一次计划时间，避免把有意暂停误判为调度故障。

如果只回退了应用，数据仍保持新版本格式。先用下表判断旧程序能否读取，不能仅凭就绪探针恢复流量。

## 回退到上一版 binary

若没有下表中的不兼容变化，可逐台回退。仅修改 `App::cron` 时要单独核对计划代次。能正常启动的旧版本也可能读不懂新任务。

| 新版本变更项 | 旧 binary 的表现 | 回退前置动作 |
| --- | --- | --- |
| Task SQL 记录 `format_version` 变化 | 探针与领取遇到未知 `format_version` 返回 `CorruptRecord`，启动失败 | 禁止直接回退；先等新版本跑完存量记录并过保留期，或从升级前备份恢复 |
| Task SQL 表结构新增列或新终态 | 可能不识别新结构 | 按[存储回退规则](../crates/runtime/docs/TASK-STORAGE.md#降级与回退)清理或恢复 |
| Durable 帧版本升级 | 高版本兼容低版本帧（如 v3 读 v1/v2），低版本无法解码高版本写出的帧 | 同 `format_version` 变化 |
| Fabric Hello version 变化 | 新旧进程建不成 mesh session | 整批替换：全部停机后再启动上一版本，禁止滚动回退 |
| Task 执行信封格式（`ENVELOPE_FORMAT`）变化 | 可组网就绪，但低版本领到新格式记录不执行，计入 `kxed_task_unexplained_records_total{outcome="foreign_format"}` | 整批替换；先排空在途任务，按[格式检查](#不能滚动的升级)处理残留项 |
| dispatch、Task、Event 或 Resident 改字段类型或加枚举变体 | 对端解码失败（触发 `KxedFabricWireShapeMismatch`）；仅增 `#[serde(default)]` 字段或删字段可互通 | 整批替换，见 [SPEC 第 7.10 节](../docs/reference/SPEC.md#710-载荷编码与兼容) |
| 框架信封布局变化（如 `AppErr` 增减元素） | 旧调新回 502 `dispatch_reply_undecodable`，新调旧静默丢弃多出字段 | 整批替换；带 wire golden 的内部帧变化会同步抬升 `HELLO_VERSION` |
| 新版本增删或修改了 `App::cron` | 上一版构建代次更低，不覆盖或取消新版声明的计划 | 保留新计划可直接回退；需恢复旧声明时设 `KXED__TASKS__CRON__GENERATION` 为当前 `date +%s` |

### 替换版本

- **EC2**。将 `/opt/kxed/bin/kxed-example-full-backend` 链接指回 `/opt/kxed/releases/<revision>/` 下的旧版本，更新 `/etc/kxed/kxed.sha256` 后执行 `systemctl restart kxed`。见 [EC2 发布与回退](ec2/README.md#发布和退出)。
- **Kubernetes**。把 overlay 固定到旧镜像摘要。仅兼容版本可以用 `kubectl -n kxed rollout undo deployment/<name>` 滚动回退。需要整批替换时[先缩至 0](k8s/README.md#副本数hpa-与滚动)。
- **Cron**。若临时设置 `KXED__TASKS__CRON__GENERATION`，下一次正常发版前移除。固定 `SOURCE_DATE_EPOCH` 时核对[计划代次](../crates/runtime/docs/TASK.md#5-trigger-和-cron-occurrence)。

回退后确认就绪、业务请求、集群会话与任务领取都恢复，再切入流量。`foreign_format` 指标仍增长时，检查是否有错误版本的进程继续运行。
