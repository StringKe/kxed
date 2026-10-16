# AWS 多机运行脚本

本目录是 [参考环境](../README.md#测试配置) 上多机验收的驱动脚本。脚本在数据库兼控制机上运行，负责准备 ssh 放置与 NFS 共享目录、分发 binary、启停数据库、按门禁运行 benchmark binary、采集 ENA 与 MySQL 诊断，并把日志汇总成 [验收记录](../../docs/verification/README.md) 使用的表格行。阈值与判定以 [性能与容量验收](../../docs/BENCH.md) 为准，脚本只负责运行与采集。

| 文件 | 用途 |
| --- | --- |
| `run.sh` | 控制机上的全部操作，按子命令分 |
| `report.sh` | 只读日志的汇总，可在控制机或本机运行，需要 `jq` |
| `env.sh` | 两个脚本共用的配置与默认值 |
| `task.sh` | `run.sh` 的 `task` 与 `batch` 子命令 |
| `task_table.jq` | `report.sh task` 的 jq 程序 |

## 变量

全部变量都有默认值，默认值对应参考环境，用同名环境变量覆盖。binary 直接读取的变量：

| 变量 | 默认值 | 说明 |
| --- | --- | --- |
| `KXED_BENCH_LAUNCHER` | `ssh` | 各放置的全部变量与 ssh 前提见 [实例放置](../README.md#实例放置)，下面只列脚本给出的默认值 |
| `KXED_BENCH_SSH_HOSTS` | `10.50.0.11` 至 `10.50.0.20` | 测试机内网 IP，逗号分隔；主机数同时决定 `orch` 的 `KXED_BENCH_FABRIC_N`、PID 起点、ENA 采集与 NFS 挂载范围 |
| `KXED_BENCH_SSH_USER` | `ec2-user` | |
| `KXED_BENCH_SSH_BINARY_DIR` | `/data/kxed-bin` | 每台测试机与控制机上的实例 binary 目录 |
| `KXED_BENCH_SSH_NETFILTER` | 未设置 | 设为 `1` 时 Resident 的 R10 与 R11 在测试机上注入分区，测试机需安装 `iptables-nft` 并允许免密 `sudo`；launcher 对 `KXED_BENCH_SSH_HOSTS` 的全部主机替换 filter 表，带分区注入的运行要么全部主机都装 `iptables-nft`，要么把主机列表限定为实际用到的三台 |
| `KXED_BENCH_SHARED_DIR` | `/data/kxed-shared` | 控制机导出、测试机以同一路径挂载的 NFS 目录 |
| `KXED_BENCH_FABRIC_N` | 主机数 | 只影响 `multi ... orch` |

只由脚本使用的变量：

| 变量 | 默认值 | 说明 |
| --- | --- | --- |
| `KXED_BENCH_AWS_DB_PASSWORD` | 无 | PostgreSQL 与 MySQL 的口令。`db up pg/mysql`、`task pg/mysql` 与含这两种数据源的 `batch` 未设置时直接失败 |
| `KXED_BENCH_AWS_CTL_HOST` | `10.50.0.10` | 控制机内网 IP：NFS 服务端、数据库地址、Redis/Valkey 绑定地址、`orch` 的第 N+1 个实例位 |
| `KXED_BENCH_AWS_CTL_DIR` | `/data/kxed-ctl` | 控制进程的 binary 目录，必须与 `KXED_BENCH_SSH_BINARY_DIR` 不同 |
| `KXED_BENCH_AWS_SUBNET` | `10.50.0.0/24` | NFS 导出范围 |
| `KXED_BENCH_AWS_SSH_KEY` | `~/.ssh/kxed-bench-ctl` | 控制机登录测试机与自身的专用密钥 |
| `KXED_BENCH_AWS_LOG_DIR` | `/data/kxed-runlogs` | 全部日志 |
| `KXED_BENCH_AWS_TMP_DIR` | `/data/kxed-tmp` | 运行目录与 SQLite 的 `TMPDIR` |
| `KXED_BENCH_AWS_DB_DIR` | `/data/kxed-db` | 数据库数据目录，每种数据源一个子目录 |
| `KXED_BENCH_AWS_STATE_DIR` | `/data/kxed-db-state` | `setup` 前的 `authorized_keys` 与 `~/.ssh/config` 副本 |
| `KXED_BENCH_AWS_TRASH_DIR` | `/data/.trash` | `db down` 与 `teardown` 把目录移到这里，不直接删除 |
| `KXED_BENCH_AWS_ENA_IFACE` | `ens5` | ENA 网卡名 |
| `KXED_BENCH_AWS_IDLE_SECS` | `30` | `single one` 运行前的空闲等待 |
| `KXED_BENCH_AWS_PID_STEP` | `300000` | 第 i 台测试机的 PID 起点为 i × 步长，控制机为（主机数 + 2）× 步长 |
| `KXED_BENCH_AWS_DB_NAME` | `kxed_bench` | |
| `KXED_BENCH_AWS_PG_IMAGE` 等 | 见 `env.sh` | 四种数据库镜像，默认版本与 [测试配置](../README.md#测试配置) 一致 |
| `KXED_BENCH_AWS_DB_KINDS` | `pg mysql redis valkey` | `batch` 依次运行的数据源 |
| `KXED_BENCH_AWS_RESIDENT_REPS` | `3` | `batch` 中 Resident 的重复次数 |

口令只从 `KXED_BENCH_AWS_DB_PASSWORD` 读取：容器通过 `docker run -e POSTGRES_PASSWORD` 这类只带变量名的参数继承，MySQL 客户端通过 `MYSQL_PWD` 继承，连接串中的口令做 URL 编码后只传给 `kxed-task-orchestrator`，不写入日志和命令行参数。建议用 `read -rs KXED_BENCH_AWS_DB_PASSWORD && export KXED_BENCH_AWS_DB_PASSWORD` 输入，不写进 shell 历史。

## 前置条件

每一轮都要重新准备 ssh 授权与 NFS，上一轮的 `teardown` 已经撤销。

1. 构建 release binary。参考环境的 binary 在 `amazonlinux:2023` 容器内构建，目标 `aarch64-unknown-linux-gnu`：

   ```bash
   docker run -d --name kxed-al2023-build --platform linux/arm64 \
     -v "$PWD":/work -v kxed-al2023-target:/target -v kxed-al2023-cargo:/root/.cargo/registry \
     amazonlinux:2023 sleep infinity
   docker exec kxed-al2023-build bash -lc 'dnf install -y gcc gcc-c++ make perl-core openssl-devel pkgconf-pkg-config cmake git clang && curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain none'
   docker exec kxed-al2023-build bash -lc 'cd /work && CARGO_TARGET_DIR=/target cargo build --release --locked -p kxed-bench --bins'
   ```

   rustup 不装默认工具链，在 `/work` 下由 `rust-toolchain.toml` 选定并自动安装固定版本。之后复用同一容器与两个卷。`target/release` 里与 binary 同名的 `.d` 依赖文件不要复制。
2. 把 binary 放到控制机的 `KXED_BENCH_AWS_CTL_DIR`，把本目录放到控制机，例如 `/data/kxed-run`：

   ```bash
   docker cp kxed-al2023-build:/target/release/kxed-gates ./out/   # 其余 kxed-* 同样复制
   scp ./out/kxed-* ec2-user@<控制机公网 IP>:/data/kxed-ctl/
   scp -r benchmark/aws ec2-user@<控制机公网 IP>:/data/kxed-run
   ```

3. 控制机安装 `docker`、`jq`、`nfs-utils`，测试机安装 `nfs-utils` 与 `ethtool`。
4. 在控制机生成专用密钥 `ssh-keygen -t ed25519 -N '' -f ~/.ssh/kxed-bench-ctl`，再从本机经控制机跳转，把公钥加进每台测试机的 `authorized_keys`：

   ```bash
   ssh ec2-user@<控制机公网 IP> cat .ssh/kxed-bench-ctl.pub >kxed-bench-ctl.pub
   for ip in 10.50.0.11 10.50.0.12 10.50.0.13 10.50.0.14 10.50.0.15 10.50.0.16 10.50.0.17 10.50.0.18 10.50.0.19 10.50.0.20; do
     ssh -J ec2-user@<控制机公网 IP> ec2-user@$ip 'cat >>~/.ssh/authorized_keys' <kxed-bench-ctl.pub
   done
   ```

5. 在控制机运行 `./run.sh setup`，再运行 `./run.sh push-bin`。`setup` 写入控制机的 `~/.ssh/config`（保留原有内容），授权控制机登录自身（`orch` 的第 N+1 个实例位在控制机上），启动 NFS 导出并在测试机挂载。`push-bin` 把 `KXED_BENCH_AWS_CTL_DIR` 的全部 `kxed-*` 复制到每台测试机与控制机的 `KXED_BENCH_SSH_BINARY_DIR`，逐台比对 SHA-256，输出的摘要写进验收记录，然后在全部测试机与控制机上执行一次 `sync; echo 3 | sudo tee /proc/sys/vm/drop_caches` 并打印各机的 `Cached`（[实例放置](../README.md#实例放置) 的测量前提）。之后每次运行时 ssh launcher 还会在首次启动某个 binary 前核对远端摘要与控制机本地文件一致，漏跑 `push-bin` 的机器会被拒绝。

## 子命令与门禁

`multi`、`task` 与 `single one` 每次运行前都执行 `pids`，`multi` 与 `task` 在运行前后各采一次 ENA。性能命令串行执行，不要并行运行两个子命令。

| 命令 | 运行的 binary | BENCH 门禁 |
| --- | --- | --- |
| `run.sh single all <label>` | 每台测试机同时运行 `kxed-gates --single-process` | 3.1、3.2 的单实例指标，按 3.8 取 10 台均值、最小值与最大值 |
| `run.sh single one <label> [args]` | 第 1 台测试机运行 `kxed-gates`，默认 `--single-process` | 同机 A/B 对照；`--channel-control` 等只需一台机器的对照 |
| `run.sh multi <label> gates [args]` | `kxed-gates`，可加 `--http-control`、`--network-control` | 3.1 至 3.3 |
| `run.sh multi <label> orch` | `kxed-fabric-orchestrator`，主机列表追加控制机作 late process 的实例位；画像预检只要求前 `KXED_BENCH_FABRIC_N` 台同画像，控制机画像写进 `ORCH_CONFIG` 的 `launcher_settings.late_hosts_profile` | 3.3、3.4 |
| `run.sh multi <label> resident [args]` | `kxed-resident-orchestrator`，`KXED_BENCH_RESIDENT_READYZ=1` | 3.5（R10 与 R11 需要 `KXED_BENCH_SSH_NETFILTER=1`；launcher 对 `KXED_BENCH_SSH_HOSTS` 的全部主机执行 `sudo -n iptables-restore`，全部主机都装 `iptables-nft`，或运行时设 `KXED_BENCH_SSH_HOSTS=10.50.0.11,10.50.0.12,10.50.0.13` 只列实际用到的三台） |
| `run.sh multi <label> event [args]` | `kxed-event-orchestrator` | 3.7 |
| `run.sh multi <label> dispatch [args]` | `kxed-dispatch-orchestrator` | 诊断入口，不替代门禁 |
| `run.sh multi <label> surfaces [args]` | `kxed-surfaces`，S12、S18 等所需连接串按 [benchmark README](../README.md) 另行设置；`all` 含只接受本机放置的 S20，ssh 放置下按编号列出 S20 以外的面 | 3.9 |
| `run.sh multi <label> saturate [args]` | `kxed-saturate` | 2.1 |
| `run.sh db up\|down <kind>` | 无；启停数据库容器，`up` 打印实际配置 | 3.6 的数据源配置 |
| `run.sh task <kind> <label> [args]` | `kxed-task-orchestrator`；MySQL 另采 slow log 与行锁等待 | 3.6，四种数据源各一次 |
| `run.sh batch [tag]` | 依次运行上面除 `surfaces`、`saturate` 外的全部项，再逐个数据源 `db up`、`task`、`db down` | 3.1 至 3.7 一个完整批次；单项失败不中断，结束时列出失败项并以非零退出 |
| `run.sh ena <label>` / `run.sh pids` | 无 | ssh 放置要求的不重叠 PID 起点；ENA 用于解释 3.7 的大载荷结果 |
| `run.sh drop-caches` | 无；在全部测试机与控制机上清页缓存，`push-bin` 结束时已自动执行一次 | ssh 放置的测量前提；换 binary 目录做 A/B 前单独运行 |

`report.sh` 把日志汇总成记录用的表格行：

| 命令 | 输入 | 输出 |
| --- | --- | --- |
| `report.sh single <dir>` | `single all` 的日志目录 | B0 至 F3 各指标的 n、均值、最小值、最大值，`max_in_flight` 与 `GATES PASS` 计数 |
| `report.sh task <log>` | `task` 的日志 | FIXED、SUST、PHASE、GRAPH、IDLE 表格行，清理残留与存储错误行数 |
| `report.sh event <log>` | `multi ... event` 的日志 | 传播与纯计算表格行 |
| `report.sh dispatch <log>` | `multi ... dispatch` 的日志 | dispatch 对照表格行 |
| `report.sh dispatch-n1 <log>...` | 同上 | 轻量 dispatch N=1 各轮样本与中位数 |
| `report.sh ena <file>...` | `ena-<label>.txt` | 每台机器每个计数的非零增量 |
| `report.sh mysql <label>` | `KXED_BENCH_AWS_LOG_DIR` 下的 `slow-<label>.log` 与 `locks-<label>.txt` | slow log 按语句聚合、耗时分桶与行锁等待汇总 |

## 示例

完整批次：

```bash
cd /data/kxed-run
read -rs KXED_BENCH_AWS_DB_PASSWORD && export KXED_BENCH_AWS_DB_PASSWORD
./run.sh batch cur 2>&1 | tee -a /data/kxed-runlogs/batch-cur.log
./report.sh single /data/kxed-runlogs/single-cur
./report.sh task /data/kxed-runlogs/mysql-cur.log
./report.sh mysql mysql-cur
./report.sh ena /data/kxed-runlogs/ena-*.txt
```

两个构建同机交替 A/B：把两份 binary 分别放到不同目录，逐次覆盖目录变量。第二次 `push-bin` 结束时清页缓存，两份 binary 从同样的缓存状态开始；binary 已在各机上时改用 `./run.sh drop-caches`。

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

同一数据库实例上连续运行 20 次 Task 矩阵：

```bash
./run.sh db up pg
for r in $(seq 1 20); do ./run.sh task pg pg-rep-$r; done
./run.sh db down pg
```

## 新 revision 取证

依赖 AWS 参考环境的门槛在新 revision 上取得证据的步骤：按前置条件构建并 `push-bin`（结束时清页缓存），再依次运行 `batch`、`multi <label> surfaces`、`multi <label> saturate`、S21 soak（`KXED_BENCH_SURFACES_SOAK_HOSTS=10 ./run.sh multi <label> surfaces soak`，约 2 小时）、带 `KXED_BENCH_SSH_NETFILTER=1` 的 3 次 `multi <label> resident` 与 `multi <label> dispatch --local-breakdown`，最后写一份以该 revision 命名的验收记录并登记索引。只复测部分面时，记录开头写明复测范围与没有复测的项。

## 产出

全部写在控制机 `KXED_BENCH_AWS_LOG_DIR`：

| 文件 | 内容 |
| --- | --- |
| `<label>.log` | binary 的 stdout 与 stderr，最后一行是 PASS 或 FAIL 汇总 |
| `<label>/<ip>.log` | `single all` 每台测试机的输出，末行 `EXIT=` |
| `ena-<label>.txt` | 运行前后的 ENA 计数 |
| `dblog-<label>.log` | 本次运行期间的数据库容器日志 |
| `slow-<label>.log`、`locks-<label>.txt` | MySQL 的 slow log 增量与每 0.5s 的行锁等待采样 |
| `db-<kind>-<时间>.log` | `db down` 时保存的完整容器日志 |

`resident` 失败时保留的临时目录在 `KXED_BENCH_SHARED_DIR` 下。

## 清理

写完验收记录后，先把需要保留的日志复制到本机：`scp -r ec2-user@<控制机公网 IP>:/data/kxed-runlogs ./`。然后在控制机运行 `./run.sh teardown`，它依次：

1. 对仍在运行的数据库执行 `db down`。
2. 在每台测试机卸载并移除共享目录，把 `KXED_BENCH_AWS_TMP_DIR` 移入回收站，从 `authorized_keys` 删除专用公钥。
3. 停止 `nfs-server`，移走 `/etc/exports.d/kxed.exports` 并重新加载导出。
4. 还原控制机的 `authorized_keys` 与 `~/.ssh/config`。
5. 把专用密钥、日志、运行目录、共享目录与状态目录移入 `KXED_BENCH_AWS_TRASH_DIR/run-<时间>`。

`teardown` 保留测试机与控制机的 binary 目录。不再需要时在 `teardown` 之前移入回收站，那时专用密钥仍可登录测试机，例如 `ssh 10.50.0.11 'sudo mkdir -p /data/.trash && sudo mv /data/kxed-bin /data/.trash/'`。
