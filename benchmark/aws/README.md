# 在 AWS 上运行多机基准

先核对[机器规格](../README.md#测试配置)和[前置条件](#前置条件)。`run.sh` 会通过 SSH 操作远端主机。只需汇总已有日志时，使用 `report.sh`。

[运行示例](#示例) · [收集结果](#产出) · [判断是否通过](../docs/BENCH.md) · [清理](#清理)

| 文件 | 用途 |
| --- | --- |
| `run.sh` | 控制机操作主入口，按子命令分发准备、运行、采集与清理 |
| `report.sh` | 只读日志汇总工具，可在控制机或本机运行（依赖 `jq`） |
| `env.sh` | 两个脚本共用的默认配置与环境变量加载 |
| `task.sh` | `run.sh` 的 `task` 与 `batch` 子命令实现 |
| `task_table.jq` | `report.sh task` 使用的 jq 汇总脚本 |

## 只复核一轮已有结果

把控制机上的同一轮日志保存在独立目录，核对提交、主机和负载名。以下命令在 `benchmark/aws/` 目录下执行。将 `logs` 指向本机保存的那一轮，示例文件名与下文的 `single-cur` 和 `mysql-cur` 一致。

```bash
logs="$PWD/kxed-runlogs"
./report.sh single "$logs/single-cur"
./report.sh task "$logs/mysql-cur.log"
KXED_BENCH_AWS_LOG_DIR="$logs" ./report.sh mysql mysql-cur
```

`task` 接收日志文件路径，`mysql` 按标签从日志目录找慢查询和锁等待记录。汇总表要与原始日志末尾的成功标记一起核对。缺少节点或阶段时，列出缺项，不能用另外一轮的样本补齐。

## 变量

所有变量均提供与参考环境一致的默认值，支持同名环境变量覆盖。benchmark 二进制直接读取的变量如下（完整语义见 [实例放置](../README.md#实例放置)）：

| 变量 | 默认值 | 说明 |
| --- | --- | --- |
| `KXED_BENCH_LAUNCHER` | `ssh` | 实例放置后端 |
| `KXED_BENCH_SSH_HOSTS` | `10.50.0.11` 至 `10.50.0.20` | 测试机内网 IP（逗号分隔）；主机数决定 `orch` 节点数、PID 起点、ENA 采集与 NFS 挂载范围 |
| `KXED_BENCH_SSH_USER` | `ec2-user` | SSH 登录用户名 |
| `KXED_BENCH_SSH_BINARY_DIR` | `/data/kxed-bin` | 测试机与控制机上的 worker 二进制目录 |
| `KXED_BENCH_SSH_NETFILTER` | 未设置 | 设为 `1` 时启用 Resident R10/R11 网络分区注入（需 `iptables-nft` 与免密 `sudo`） |
| `KXED_BENCH_SHARED_DIR` | `/data/kxed-shared` | 控制机导出、测试机同路径挂载的 NFS 共享目录 |
| `KXED_BENCH_FABRIC_N` | 主机数 | `multi ... orch` 的初始节点数 |

仅由驱动脚本读取的变量：

| 变量 | 默认值 | 说明 |
| --- | --- | --- |
| `KXED_BENCH_AWS_DB_PASSWORD` | 无 | PG 与 MySQL 口令；运行 `db up pg/mysql`、`task pg/mysql` 或含两者的 `batch` 前必填 |
| `KXED_BENCH_AWS_CTL_HOST` | `10.50.0.10` | 控制机内网 IP（兼作 NFS 服务端、数据库地址与 `orch` 第 `N+1` 实例位） |
| `KXED_BENCH_AWS_CTL_DIR` | `/data/kxed-ctl` | 控制进程二进制目录，必须与 `KXED_BENCH_SSH_BINARY_DIR` 不同 |
| `KXED_BENCH_AWS_SUBNET` | `10.50.0.0/24` | NFS 导出网段 |
| `KXED_BENCH_AWS_SSH_KEY` | `~/.ssh/kxed-bench-ctl` | 控制机登录测试机与自身的专用密钥 |
| `KXED_BENCH_AWS_LOG_DIR` | `/data/kxed-runlogs` | 运行日志与诊断产物目录 |
| `KXED_BENCH_AWS_TMP_DIR` | `/data/kxed-tmp` | 运行临时目录与 SQLite `TMPDIR` |
| `KXED_BENCH_AWS_DB_DIR` | `/data/kxed-db` | 数据库持久化根目录（每种数据源一个子目录） |
| `KXED_BENCH_AWS_STATE_DIR` | `/data/kxed-db-state` | `setup` 修改前的 `authorized_keys` 与 `~/.ssh/config` 备份 |
| `KXED_BENCH_AWS_TRASH_DIR` | `/data/.trash` | `db down` 与 `teardown` 移入数据的回收目录 |
| `KXED_BENCH_AWS_ENA_IFACE` | `ens5` | ENA 网卡名 |
| `KXED_BENCH_AWS_IDLE_SECS` | `30` | `single one` 运行前的静置等待秒数 |
| `KXED_BENCH_AWS_PID_STEP` | `300000` | 第 `i` 台测试机 PID 起点为 `i × 步长`，控制机为 `(主机数 + 2) × 步长` |
| `KXED_BENCH_AWS_DB_NAME` | `kxed_bench` | 测试数据库名 |
| `KXED_BENCH_AWS_PG_IMAGE` 等 | 见 `env.sh` | 四种数据库容器镜像，默认版本与 [测试配置](../README.md#测试配置) 一致 |
| `KXED_BENCH_AWS_DB_KINDS` | `pg mysql redis valkey` | `batch` 顺序执行的数据源列表 |
| `KXED_BENCH_AWS_RESIDENT_REPS` | `3` | `batch` 中 Resident 门禁的重复轮数 |

分区与凭据安全说明：

- 分区注入范围：开启 `KXED_BENCH_SSH_NETFILTER=1` 时，launcher 会替换 `KXED_BENCH_SSH_HOSTS` 全部主机的 filter 表；要么在全部主机安装 `iptables-nft`，要么将 `KXED_BENCH_SSH_HOSTS` 限定为实际使用的三台（如 `10.50.0.11,10.50.0.12,10.50.0.13`）。
- 口令隔离：用 `read -rs KXED_BENCH_AWS_DB_PASSWORD && export KXED_BENCH_AWS_DB_PASSWORD` 录入；容器经同名环境变量继承、MySQL 客户端经 `MYSQL_PWD` 继承、连接串口令经 URL 编码仅传给 `kxed-task-orchestrator`，不落盘或进入命令行参数。

## 前置条件

上一轮 `teardown` 会撤销 SSH 授权与 NFS，每轮验收前按以下步骤初始化：

1. 在 `amazonlinux:2023` 容器内构建 `aarch64-unknown-linux-gnu` release 二进制（工具链由 `/work/rust-toolchain.toml` 自动选定，后续可复用容器与缓存卷）：

   ```bash
   docker run -d --name kxed-al2023-build --platform linux/arm64 \
     -v "$PWD":/work -v kxed-al2023-target:/target -v kxed-al2023-cargo:/root/.cargo/registry \
     amazonlinux:2023 sleep infinity
   docker exec kxed-al2023-build bash -lc 'dnf install -y gcc gcc-c++ make perl-core openssl-devel pkgconf-pkg-config cmake git clang && curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain none'
   docker exec kxed-al2023-build bash -lc 'cd /work && CARGO_TARGET_DIR=/target cargo build --release --locked -p kxed-bench --bins'
   ```

2. 提取二进制（跳过同名 `.d` 文件）与本脚本目录并上传至控制机：

   ```bash
   docker cp kxed-al2023-build:/target/release/kxed-gates ./out/   # 其余 kxed-* 同样复制
   scp ./out/kxed-* ec2-user@<控制机公网 IP>:/data/kxed-ctl/
   scp -r benchmark/aws ec2-user@<控制机公网 IP>:/data/kxed-run
   ```

3. 控制机安装 `docker`、`jq`、`nfs-utils`，每台测试机安装 `nfs-utils` 与 `ethtool`。
4. 在控制机生成专用密钥 `ssh-keygen -t ed25519 -N '' -f ~/.ssh/kxed-bench-ctl`，并将公钥分发至全部测试机：

   ```bash
   ssh ec2-user@<控制机公网 IP> cat .ssh/kxed-bench-ctl.pub >kxed-bench-ctl.pub
   for ip in 10.50.0.11 10.50.0.12 10.50.0.13 10.50.0.14 10.50.0.15 10.50.0.16 10.50.0.17 10.50.0.18 10.50.0.19 10.50.0.20; do
     ssh -J ec2-user@<控制机公网 IP> ec2-user@$ip 'cat >>~/.ssh/authorized_keys' <kxed-bench-ctl.pub
   done
   ```

5. 在控制机依次运行 `./run.sh setup` 与 `./run.sh push-bin`：
   - `setup` 配置 `~/.ssh/config`、授权控制机登录自身（供 `orch` 第 `N+1` 实例位使用），并导出与挂载 NFS。
   - `push-bin` 将 `kxed-*` 分发至全集群 `KXED_BENCH_SSH_BINARY_DIR`、逐机核对 SHA-256（供写入验收记录），并在全集群执行一次 `drop_caches` 打印 `Cached`。

## 子命令与门禁

所有性能子命令必须串行运行。`multi`、`task` 与 `single one` 运行前自动重置 `pids`，`multi` 与 `task` 运行前后自动采集 ENA 计数：

| 命令 | 运行的 binary | 对应 BENCH 门禁 |
| --- | --- | --- |
| `run.sh single all <label>` | 10 台测试机并发运行 `kxed-gates --single-process` | 3.1、3.2 单实例指标（按 3.8 汇总均值、最小与最大值） |
| `run.sh single one <label> [args]` | 第 1 台测试机运行 `kxed-gates`（默认 `--single-process`） | 同机 A/B 对照与 `--channel-control` |
| `run.sh multi <label> gates [args]` | `kxed-gates`（可附 `--http-control`、`--network-control`） | 3.1 至 3.3 |
| `run.sh multi <label> orch` | `kxed-fabric-orchestrator`（自动追加控制机作晚到节点位，控制机画像记入 `late_hosts_profile`） | 3.3、3.4 |
| `run.sh multi <label> resident [args]` | `kxed-resident-orchestrator`（启用 `KXED_BENCH_RESIDENT_READYZ=1`） | 3.5（R10/R11 需 `KXED_BENCH_SSH_NETFILTER=1`） |
| `run.sh multi <label> event [args]` | `kxed-event-orchestrator` | 3.7 |
| `run.sh multi <label> dispatch [args]` | `kxed-dispatch-orchestrator` | 调度开销诊断入口 |
| `run.sh multi <label> surfaces [args]` | `kxed-surfaces`（外部连接串按 [benchmark README](../README.md#运行) 注入；SSH 下显式列出除 S20 外的面） | 3.9 |
| `run.sh multi <label> saturate [args]` | `kxed-saturate` | 2.1 |
| `run.sh db up\|down <kind>` | 启停指定数据库容器，`up` 打印生效配置 | 3.6 数据源准备 |
| `run.sh task <kind> <label> [args]` | `kxed-task-orchestrator`（MySQL 额外采集 slow log 与行锁等待） | 3.6（四种数据源各跑一轮） |
| `run.sh batch [tag]` | 顺序跑完除 `surfaces`、`saturate` 外的全部门禁及四数据源 `task`（单项失败不中断，末尾汇总返回非零） | 3.1 至 3.7 完整批次 |
| `run.sh ena <label>` / `run.sh pids` | 采集 ENA 网卡计数；设置各机互不重叠 PID 起点 | SSH 放置前提与 3.7 大载荷诊断 |
| `run.sh drop-caches` | 全集群清理系统页缓存（`push-bin` 已自动执行一次） | 切换已有二进制目录做 A/B 前手动执行 |

`report.sh` 日志汇总子命令：

| 命令 | 输入 | 输出 |
| --- | --- | --- |
| `report.sh single <dir>` | `single all` 日志目录 | B0 至 F3 的样本数、均值、最值、`max_in_flight` 与 `GATES PASS` 计数 |
| `report.sh task <log>` | `task` 日志文件 | FIXED、SUST、PHASE、GRAPH、IDLE 表格行及残留与存储错误计数 |
| `report.sh event <log>` | `multi ... event` 日志 | 事件传播与计算吞吐表格行 |
| `report.sh dispatch <log>` | `multi ... dispatch` 日志 | dispatch 对照表格行 |
| `report.sh dispatch-n1 <log>...` | 同上 | 轻量 dispatch N=1 各轮样本与中位数 |
| `report.sh ena <file>...` | `ena-<label>.txt` | 每台主机非零增量的 ENA 计数 |
| `report.sh mysql <label>` | `slow-<label>.log` 与 `locks-<label>.txt` | MySQL 慢查询聚合、耗时分桶与行锁等待汇总 |

## 示例

运行完整批次并汇总报告：

```bash
cd /data/kxed-run
read -rs KXED_BENCH_AWS_DB_PASSWORD && export KXED_BENCH_AWS_DB_PASSWORD
./run.sh batch cur 2>&1 | tee -a /data/kxed-runlogs/batch-cur.log
./report.sh single /data/kxed-runlogs/single-cur
./report.sh task /data/kxed-runlogs/mysql-cur.log
./report.sh mysql mysql-cur
./report.sh ena /data/kxed-runlogs/ena-*.txt
```

两份构建同机交替 A/B（各自独立目录，`push-bin` 末尾自动清页缓存；若二进制已在机器上则先跑 `./run.sh drop-caches`）：

```bash
for v in base head; do
  KXED_BENCH_AWS_CTL_DIR=/data/kxed-ctl-$v KXED_BENCH_SSH_BINARY_DIR=/data/kxed-bin-$v ./run.sh push-bin
done
for r in 1 2 3; do
  for v in base head; do
    KXED_BENCH_AWS_CTL_DIR=/data/kxed-ctl-$v KXED_BENCH_SSH_BINARY_DIR=/data/kxed-bin-$v ./run.sh single one ab-$v-$r
  done
done
```

单数据库连续运行 20 轮持久 Task 矩阵：

```bash
./run.sh db up pg
for r in $(seq 1 20); do ./run.sh task pg pg-rep-$r; done
./run.sh db down pg
```

## 新 revision 取证

在新 revision 上采集完整 AWS 参考环境证据时，按以下顺序执行：

1. 按前置条件构建新二进制并执行 `./run.sh push-bin`（自动完成 SHA-256 校验与清页缓存）。
2. 依次运行 `./run.sh batch <label>`、`./run.sh multi <label> surfaces ...` 与 `./run.sh multi <label> saturate`。
3. 运行 2 小时 soak（`KXED_BENCH_SURFACES_SOAK_HOSTS=10 ./run.sh multi <label> surfaces soak`）、带 `KXED_BENCH_SSH_NETFILTER=1` 的 3 轮 `multi <label> resident` 及 `multi <label> dispatch --local-breakdown`。
4. 编写以该 revision 命名的验收记录并更新索引；若仅局部复测，须在记录开头写明复测范围与未复测项。

## 产出

所有日志统一写入控制机的 `KXED_BENCH_AWS_LOG_DIR`（`resident` 失败保留目录位于 `KXED_BENCH_SHARED_DIR` 下）：

| 文件 | 内容 |
| --- | --- |
| `<label>.log` | 基准二进制的 stdout 与 stderr，末行为 PASS 或 FAIL 汇总 |
| `<label>/<ip>.log` | `single all` 下每台测试机的独立输出，末行记录 `EXIT=` |
| `ena-<label>.txt` | 运行前后的 ENA 网卡计数快照 |
| `dblog-<label>.log` | 单次运行窗口内的数据库容器日志 |
| `slow-<label>.log`、`locks-<label>.txt` | MySQL slow log 增量与每 0.5s 一次的行锁等待采样 |
| `db-<kind>-<时间>.log` | `db down` 时归档的完整容器日志 |

## 清理

`teardown` 只负责测试机和控制机上的软件及文件清理。实例、卷和网络资源由创建它们的环境管理。结束后单独核对仍在计费的资源。

先将需保留的日志拉回本机（`scp -r ec2-user@<控制机公网 IP>:/data/kxed-runlogs ./`），再在控制机运行 `./run.sh teardown` 依次完成清理：

1. 对仍在运行的数据库执行 `db down`。
2. 卸载并移除全部测试机的共享目录，将 `KXED_BENCH_AWS_TMP_DIR` 移入回收站，并清理测试机 `authorized_keys` 中的专用公钥。
3. 停止 `nfs-server`，移走 `/etc/exports.d/kxed.exports` 并重载导出表。
4. 还原控制机的 `authorized_keys` 与 `~/.ssh/config`。
5. 将专用密钥、日志、运行目录、共享目录与状态备份统一移入 `KXED_BENCH_AWS_TRASH_DIR/run-<时间>`。

`teardown` 默认保留各机的二进制目录；若需一并回收，请在 `teardown` 撤销密钥前执行，例如 `ssh 10.50.0.11 'sudo mkdir -p /data/.trash && sudo mv /data/kxed-bin /data/.trash/'`。
