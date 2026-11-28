#!/usr/bin/env bash
# 在 AWS 控制机上准备环境、分发 binary、启停数据库并运行门禁；用法与变量见同目录 README.md。
# 远端命令里的变量有意在控制机展开。
# shellcheck disable=SC2029
set -euo pipefail

# shellcheck source=benchmark/aws/env.sh
source "$(dirname "${BASH_SOURCE[0]}")/env.sh"
# shellcheck source=benchmark/aws/task.sh
source "$(dirname "${BASH_SOURCE[0]}")/task.sh"

usage() {
  cat >&2 <<'EOF'
usage: run.sh <command> [args]
  setup                         控制机 ssh 配置、自身授权、NFS 导出与测试机挂载
  push-bin                      把 KXED_BENCH_AWS_CTL_DIR 的 binary 复制到每台机器的 KXED_BENCH_SSH_BINARY_DIR，核对 SHA-256 后清页缓存
  drop-caches                   在全部测试机与控制机上清页缓存（换 binary 目录做 A/B 前单独运行）
  db up|down <pg|mysql|redis|valkey>
  pids                          为各机设置不重叠的 PID 起点
  ena <label>                   采集各测试机 ENA allowance_exceeded 计数
  single all <label>            全部测试机同时运行 kxed-gates --single-process
  single one <label> [args]     空闲 KXED_BENCH_AWS_IDLE_SECS 秒后在第 1 台测试机运行 kxed-gates（默认 --single-process）
  multi <label> <step> [args]   step: gates|orch|resident|event|dispatch|surfaces|saturate
  task <kind> <label> [args]    数据库须已启动；运行 kxed-task-orchestrator 并复核残留
  batch [tag]                   完整批次：单实例、多进程门禁、四种数据源 Task 矩阵
  teardown                      卸载 NFS、撤销授权，把运行目录移入 KXED_BENCH_AWS_TRASH_DIR
EOF
}

q() {
  printf '%q' "$1"
}

# scp 的 -l 是限速，登录用户只能写在目标地址里。
scp_opts=(-o BatchMode=yes -o StrictHostKeyChecking=accept-new -i "$KXED_BENCH_AWS_SSH_KEY")
ssh_opts=("${scp_opts[@]}" -l "$KXED_BENCH_SSH_USER")

rsh() {
  ssh "${ssh_opts[@]}" "$@"
}

# 对每台主机并行执行函数 $1，任何一台失败即整体失败。
parallel() {
  local fn=$1 pids=() rc=0 h p
  shift
  for h in "$@"; do
    "$fn" "$h" &
    pids+=("$!")
  done
  for p in "${pids[@]}"; do
    wait "$p" || rc=1
  done
  ((rc == 0)) || {
    echo "FAIL: $fn failed on at least one host" >&2
    return 1
  }
}

mysql_exec() {
  MYSQL_PWD="$KXED_BENCH_AWS_DB_PASSWORD" docker exec -e MYSQL_PWD kxed-bench-mysql mysql -uroot "$@"
}

mount_shared() {
  local s t
  s=$(q "$KXED_BENCH_SHARED_DIR") t=$(q "$KXED_BENCH_AWS_TMP_DIR")
  rsh "$1" "sudo mkdir -p $s && { mountpoint -q $s || sudo mount -t nfs $KXED_BENCH_AWS_CTL_HOST:$s $s; } && mkdir -p $t && mount | grep -F $s"
}

cmd_setup() {
  local pub="$KXED_BENCH_AWS_SSH_KEY.pub" state=$KXED_BENCH_AWS_STATE_DIR
  [[ -r "$KXED_BENCH_AWS_SSH_KEY" && -r "$pub" ]] || die "missing ssh key pair $KXED_BENCH_AWS_SSH_KEY"
  mkdir -p "$KXED_BENCH_AWS_LOG_DIR" "$KXED_BENCH_AWS_TMP_DIR" "$state"
  [[ -e "$state/authorized_keys.orig" ]] || cp ~/.ssh/authorized_keys "$state/authorized_keys.orig"
  if [[ -e ~/.ssh/config && ! -e "$state/ssh_config.orig" ]]; then
    cp ~/.ssh/config "$state/ssh_config.orig"
  fi
  {
    printf 'Host %s %s\n  IdentityFile %s\n  StrictHostKeyChecking accept-new\n  BatchMode yes\n' "${hosts[*]}" "$KXED_BENCH_AWS_CTL_HOST" "$KXED_BENCH_AWS_SSH_KEY"
    if [[ -e "$state/ssh_config.orig" ]]; then cat "$state/ssh_config.orig"; fi
  } >~/.ssh/config
  chmod 600 ~/.ssh/config
  grep -qxF "$(cat "$pub")" ~/.ssh/authorized_keys || cat "$pub" >>~/.ssh/authorized_keys
  rsh "$KXED_BENCH_AWS_CTL_HOST" true
  mkdir -p "$KXED_BENCH_SHARED_DIR"
  chmod 777 "$KXED_BENCH_SHARED_DIR"
  echo "$KXED_BENCH_SHARED_DIR $KXED_BENCH_AWS_SUBNET(rw,sync,no_subtree_check,no_root_squash)" | sudo tee /etc/exports.d/kxed.exports >/dev/null
  sudo systemctl start nfs-server
  sudo exportfs -ra
  sudo exportfs -v
  parallel mount_shared "${hosts[@]}"
}

push_one() {
  local d names=() n got
  d=$(q "$KXED_BENCH_SSH_BINARY_DIR")
  for n in "${bin_names[@]}"; do names+=("$(q "$n")"); done
  rsh "$1" "mkdir -p $d"
  scp -q "${scp_opts[@]}" "${bin_files[@]}" "$KXED_BENCH_SSH_USER@$1:$KXED_BENCH_SSH_BINARY_DIR/"
  got=$(rsh "$1" "cd $d && sha256sum -- ${names[*]}")
  [[ "$got" == "$bin_sums" ]] || die "sha256 mismatch on $1"
  echo "PASS: sha256 $1"
}

cmd_push_bin() {
  [[ "$KXED_BENCH_AWS_CTL_DIR" != "$KXED_BENCH_SSH_BINARY_DIR" ]] || die "KXED_BENCH_AWS_CTL_DIR must differ from KXED_BENCH_SSH_BINARY_DIR"
  shopt -s nullglob
  bin_files=("$KXED_BENCH_AWS_CTL_DIR"/kxed-*)
  shopt -u nullglob
  ((${#bin_files[@]} > 0)) || die "no kxed-* binaries in $KXED_BENCH_AWS_CTL_DIR"
  bin_names=("${bin_files[@]##*/}")
  bin_sums=$(cd "$KXED_BENCH_AWS_CTL_DIR" && sha256sum -- "${bin_names[@]}")
  echo "$bin_sums"
  parallel push_one "${hosts[@]}" "$KXED_BENCH_AWS_CTL_HOST"
  cmd_drop_caches
}

drop_caches_one() {
  local cached
  cached=$(rsh "$1" "sync && echo 3 | sudo tee /proc/sys/vm/drop_caches >/dev/null && grep '^Cached:' /proc/meminfo")
  echo "PASS: drop_caches $1 $cached"
}

# BENCH 3.8：刚写入的 binary 未经页缓存重新读入时 iTLB 缺失是读入后的 3 到 4 倍，测量前统一清一次。
cmd_drop_caches() {
  parallel drop_caches_one "${hosts[@]}" "$KXED_BENCH_AWS_CTL_HOST"
}

wait_until() {
  local tries=$1 _
  shift
  for _ in $(seq 1 "$tries"); do
    if "$@" >/dev/null 2>&1; then return 0; fi
    sleep 1
  done
  die "not ready after ${tries}s: $*"
}

db_up() {
  local kind=$1 dir=$2 image server cli
  case "$kind" in
  pg)
    require_db_password
    POSTGRES_PASSWORD="$KXED_BENCH_AWS_DB_PASSWORD" docker run -d --name kxed-bench-pg --network host -v "$dir:/var/lib/postgresql" \
      -e POSTGRES_PASSWORD -e POSTGRES_DB="$KXED_BENCH_AWS_DB_NAME" "$KXED_BENCH_AWS_PG_IMAGE" \
      -c shared_buffers=128MB -c max_connections=100 -c fsync=on -c synchronous_commit=on
    wait_until 120 docker exec kxed-bench-pg pg_isready -U postgres
    sleep 3
    docker exec kxed-bench-pg psql -U postgres -At -c "select version()" -c "show shared_buffers" -c "show max_connections" -c "show fsync" -c "show synchronous_commit"
    ;;
  mysql)
    require_db_password
    MYSQL_ROOT_PASSWORD="$KXED_BENCH_AWS_DB_PASSWORD" docker run -d --name kxed-bench-mysql --network host -v "$dir:/var/lib/mysql" \
      -e MYSQL_ROOT_PASSWORD -e MYSQL_DATABASE="$KXED_BENCH_AWS_DB_NAME" "$KXED_BENCH_AWS_MYSQL_IMAGE" \
      --innodb-buffer-pool-size=134217728 --max-connections=151 --innodb-flush-log-at-trx-commit=1 --sync-binlog=1 --log-bin=binlog \
      --slow-query-log=ON --long-query-time=0.2 --slow-query-log-file=/var/lib/mysql/slow.log
    wait_until 180 mysql_exec -e "select 1"
    sleep 5
    mysql_exec -N -e "select version(), @@innodb_buffer_pool_size, @@max_connections, @@innodb_flush_log_at_trx_commit, @@sync_binlog, @@log_bin, @@slow_query_log, @@long_query_time, @@performance_schema, @@transaction_isolation"
    ;;
  redis | valkey)
    if [[ "$kind" == redis ]]; then
      image=$KXED_BENCH_AWS_REDIS_IMAGE server=redis-server cli=redis-cli
    else
      image=$KXED_BENCH_AWS_VALKEY_IMAGE server=valkey-server cli=valkey-cli
    fi
    docker run -d --name "kxed-bench-$kind" --network host -v "$dir:/data" "$image" "$server" --bind "$KXED_BENCH_AWS_CTL_HOST" 127.0.0.1 \
      --protected-mode no --appendonly yes --appendfsync always --maxmemory 512mb --maxmemory-policy noeviction --save ""
    wait_until 60 docker exec "kxed-bench-$kind" "$cli" ping
    docker exec "kxed-bench-$kind" "$cli" info server | grep -E '_version:'
    docker exec "kxed-bench-$kind" "$cli" config get appendfsync
    docker exec "kxed-bench-$kind" "$cli" config get maxmemory-policy
    ;;
  esac
}

cmd_db() {
  local action=${1:-} kind=${2:-}
  db_kind_valid "$kind"
  local dir="$KXED_BENCH_AWS_DB_DIR/$kind"
  case "$action" in
  up)
    sudo mkdir -p "$dir"
    db_up "$kind" "$dir"
    ;;
  down)
    mkdir -p "$KXED_BENCH_AWS_LOG_DIR"
    docker logs "kxed-bench-$kind" >"$KXED_BENCH_AWS_LOG_DIR/db-$kind-$(stamp).log" 2>&1 || true
    docker container remove -f "kxed-bench-$kind"
    if [[ -e "$dir" ]]; then
      sudo mkdir -p "$KXED_BENCH_AWS_TRASH_DIR/db"
      sudo mv "$dir" "$KXED_BENCH_AWS_TRASH_DIR/db/$kind-$(stamp)"
    fi
    ;;
  *) die "db action must be up or down" ;;
  esac
}

pid_one() {
  local i
  for i in "${!hosts[@]}"; do
    if [[ "${hosts[$i]}" == "$1" ]]; then
      rsh "$1" "echo $(((i + 1) * KXED_BENCH_AWS_PID_STEP)) | sudo tee /proc/sys/kernel/ns_last_pid >/dev/null"
    fi
  done
}

# BENCH 3.8：信号按 worker 自报 PID 发送，各机 PID 区间不能重叠；控制机取最后一段。
cmd_pids() {
  local ctl_start=$(((${#hosts[@]} + 2) * KXED_BENCH_AWS_PID_STEP))
  ((ctl_start < $(cat /proc/sys/kernel/pid_max))) || die "KXED_BENCH_AWS_PID_STEP too large for kernel.pid_max"
  echo "$ctl_start" | sudo tee /proc/sys/kernel/ns_last_pid >/dev/null
  parallel pid_one "${hosts[@]}"
}

cmd_ena() {
  local label=$1 h counters
  for h in "${hosts[@]}"; do
    counters=$(rsh "$h" "ethtool -S $(q "$KXED_BENCH_AWS_ENA_IFACE") | grep allowance_exceeded | tr -d ' ' | tr '\n' ' '")
    echo "ENA $label $h $(now) $counters"
  done
}

gates_cmd() {
  local t args=() a
  t=$(q "$KXED_BENCH_AWS_TMP_DIR")
  for a in "$@"; do args+=("$(q "$a")"); done
  printf "cd %s && TMPDIR=%s MALLOC_ARENA_MAX=2 %s/kxed-gates %s; ec=\$?; echo EXIT=\$ec; exit \$ec" "$t" "$t" "$(q "$KXED_BENCH_SSH_BINARY_DIR")" "${args[*]}"
}

single_one_host() {
  rsh "$1" "$(gates_cmd --single-process)" >"$single_dir/$1.log" 2>&1
}

# 远端 kxed-gates 的退出码经 ssh 带回；batch 在 `||` 里调用本函数，set -e 不生效，失败必须显式返回。
cmd_single() {
  local mode=${1:-} label=${2:?label required} ec=0
  case "$mode" in
  all)
    single_dir="$KXED_BENCH_AWS_LOG_DIR/$label"
    mkdir -p "$single_dir"
    parallel single_one_host "${hosts[@]}" || ec=1
    grep -H EXIT= "$single_dir"/*.log || ec=1
    ;;
  one)
    shift 2
    (($# > 0)) || set -- --single-process
    sleep "$KXED_BENCH_AWS_IDLE_SECS"
    cmd_pids || ec=1
    echo "$label start $(now) bin=$KXED_BENCH_SSH_BINARY_DIR"
    rsh "${hosts[0]}" "$(gates_cmd "$@")" >"$KXED_BENCH_AWS_LOG_DIR/$label.log" 2>&1 || ec=1
    grep -E '^(B1|F1d|F2|F3) |EXIT=|GATES' "$KXED_BENCH_AWS_LOG_DIR/$label.log" || true
    ;;
  *) die "single mode must be all or one" ;;
  esac
  return "$ec"
}

cmd_multi() {
  local label=${1:?label required} step=${2:?step required} ctl=$KXED_BENCH_AWS_CTL_DIR cmd ec=0
  shift 2
  case "$step" in
  gates) cmd=("$ctl/kxed-gates" "$@") ;;
  orch) cmd=(env "KXED_BENCH_FABRIC_N=${KXED_BENCH_FABRIC_N:-${#hosts[@]}}" "KXED_BENCH_SSH_HOSTS=$KXED_BENCH_SSH_HOSTS,$KXED_BENCH_AWS_CTL_HOST" "$ctl/kxed-fabric-orchestrator" "$@") ;;
  resident) cmd=(env KXED_BENCH_RESIDENT_READYZ=1 "$ctl/kxed-resident-orchestrator" "$@") ;;
  event) cmd=("$ctl/kxed-event-orchestrator" "$@") ;;
  dispatch) cmd=("$ctl/kxed-dispatch-orchestrator" "$@") ;;
  surfaces) cmd=("$ctl/kxed-surfaces" "$@") ;;
  saturate) cmd=("$ctl/kxed-saturate" "$@") ;;
  *) die "unknown step: $step" ;;
  esac
  cmd_pids
  cmd_ena "$label-before" >"$KXED_BENCH_AWS_LOG_DIR/ena-$label.txt"
  echo "$label start $(now) ctl=$ctl bin=$KXED_BENCH_SSH_BINARY_DIR"
  (cd "$KXED_BENCH_AWS_TMP_DIR" && "${cmd[@]}") >"$KXED_BENCH_AWS_LOG_DIR/$label.log" 2>&1 || ec=$?
  echo "$label EXIT=$ec $(now)"
  cmd_ena "$label-after" >>"$KXED_BENCH_AWS_LOG_DIR/ena-$label.txt"
  tail -1 "$KXED_BENCH_AWS_LOG_DIR/$label.log"
  return "$ec"
}

unmount_host() {
  local s t pub
  s=$(q "$KXED_BENCH_SHARED_DIR") t=$(q "$KXED_BENCH_AWS_TMP_DIR") pub=$(q "$(cat "$KXED_BENCH_AWS_SSH_KEY.pub")")
  rsh "$1" "{ ! mountpoint -q $s || sudo umount $s; } && { [ ! -d $s ] || sudo rmdir $s; } \
    && { [ ! -d $t ] || { sudo mkdir -p $(q "$KXED_BENCH_AWS_TRASH_DIR") && sudo mv $t $(q "$KXED_BENCH_AWS_TRASH_DIR/kxed-tmp-$(stamp)"); }; } \
    && { grep -vxF $pub ~/.ssh/authorized_keys || true; } >~/.ssh/authorized_keys.kxed && chmod 600 ~/.ssh/authorized_keys.kxed \
    && mv ~/.ssh/authorized_keys.kxed ~/.ssh/authorized_keys"
}

# 测试机上的授权在最后一次登录时撤销，之后的步骤只动控制机。
cmd_teardown() {
  local kind dest d state=$KXED_BENCH_AWS_STATE_DIR
  for kind in pg mysql redis valkey; do
    if docker container inspect "kxed-bench-$kind" >/dev/null 2>&1; then cmd_db down "$kind"; fi
  done
  parallel unmount_host "${hosts[@]}"
  dest="$KXED_BENCH_AWS_TRASH_DIR/run-$(date -u +%Y%m%d-%H%M%S)"
  sudo mkdir -p "$dest"
  sudo systemctl stop nfs-server
  if [[ -e /etc/exports.d/kxed.exports ]]; then sudo mv /etc/exports.d/kxed.exports "$dest/"; fi
  sudo exportfs -ra
  if [[ -e "$state/authorized_keys.orig" ]]; then cp "$state/authorized_keys.orig" ~/.ssh/authorized_keys; fi
  if [[ -e ~/.ssh/config ]]; then sudo mv ~/.ssh/config "$dest/ssh_config"; fi
  if [[ -e "$state/ssh_config.orig" ]]; then cp "$state/ssh_config.orig" ~/.ssh/config; fi
  sudo mv "$KXED_BENCH_AWS_SSH_KEY" "$KXED_BENCH_AWS_SSH_KEY.pub" "$dest/"
  for d in "$KXED_BENCH_AWS_LOG_DIR" "$KXED_BENCH_AWS_TMP_DIR" "$KXED_BENCH_SHARED_DIR" "$state"; do
    if [[ -e "$d" ]]; then sudo mv "$d" "$dest/"; fi
  done
  echo "moved run state to $dest"
}

case "${1:-}" in
setup) cmd_setup ;;
push-bin) cmd_push_bin ;;
drop-caches) cmd_drop_caches ;;
db) cmd_db "${@:2}" ;;
pids) cmd_pids ;;
ena) cmd_ena "${2:?label required}" ;;
single) cmd_single "${@:2}" ;;
multi) cmd_multi "${@:2}" ;;
task) cmd_task "${@:2}" ;;
batch) cmd_batch "${@:2}" ;;
teardown) cmd_teardown ;;
*)
  usage
  exit 2
  ;;
esac
