# shellcheck shell=bash
# run.sh 的 task 与 batch 子命令：持久 Task 矩阵、MySQL 行锁采样与完整批次。

task_url() {
  local kind=$1 enc
  case "$kind" in
  pg | mysql)
    require_db_password
    enc=$(jq -rn --arg p "$KXED_BENCH_AWS_DB_PASSWORD" '$p | @uri')
    if [[ "$kind" == pg ]]; then
      printf 'postgres://postgres:%s@%s:5432/%s' "$enc" "$KXED_BENCH_AWS_CTL_HOST" "$KXED_BENCH_AWS_DB_NAME"
    else
      printf 'mysql://root:%s@%s:3306/%s' "$enc" "$KXED_BENCH_AWS_CTL_HOST" "$KXED_BENCH_AWS_DB_NAME"
    fi
    ;;
  redis | valkey) printf '%s://%s:6379' "$kind" "$KXED_BENCH_AWS_CTL_HOST" ;;
  esac
}

# 每 0.5s 采样一次 InnoDB 行锁等待，直到被终止；report.sh mysql 按 SAMPLE 行分组汇总。
lock_sample() {
  local out=$1 sql
  sql="select now(3), w.REQUESTING_ENGINE_TRANSACTION_ID, w.BLOCKING_ENGINE_TRANSACTION_ID, r.OBJECT_NAME, r.INDEX_NAME, r.LOCK_TYPE, r.LOCK_MODE, b.LOCK_MODE, replace(replace(left(coalesce(rt.trx_query,''),160),'\n',' '),'\t',' '), replace(replace(left(coalesce(bt.trx_query,''),160),'\n',' '),'\t',' ') from performance_schema.data_lock_waits w join performance_schema.data_locks r on r.ENGINE_LOCK_ID=w.REQUESTING_ENGINE_LOCK_ID join performance_schema.data_locks b on b.ENGINE_LOCK_ID=w.BLOCKING_ENGINE_LOCK_ID left join information_schema.innodb_trx rt on rt.trx_id=w.REQUESTING_ENGINE_TRANSACTION_ID left join information_schema.innodb_trx bt on bt.trx_id=w.BLOCKING_ENGINE_TRANSACTION_ID"
  while true; do
    echo "SAMPLE $(date -u +%T.%N | cut -c1-12)" >>"$out"
    mysql_exec -N -B -e "$sql" >>"$out" 2>/dev/null || true
    sleep 0.5
  done
}

task_residue() {
  local kind=$1 t db n
  case "$kind" in
  pg)
    for t in $(docker exec kxed-bench-pg psql -U postgres -d "$KXED_BENCH_AWS_DB_NAME" -At -c "select tablename from pg_tables where schemaname='public'"); do
      echo "rows $t $(docker exec kxed-bench-pg psql -U postgres -d "$KXED_BENCH_AWS_DB_NAME" -At -c "select count(*) from $t")"
    done
    ;;
  mysql)
    for t in $(mysql_exec -N -e "select table_name from information_schema.tables where table_schema='$KXED_BENCH_AWS_DB_NAME'" 2>/dev/null); do
      echo "rows $t $(mysql_exec -N -e "select count(*) from $KXED_BENCH_AWS_DB_NAME.$t" 2>/dev/null)"
    done
    ;;
  redis | valkey)
    local any=0
    for db in $(seq 0 15); do
      n=$(docker exec "kxed-bench-$kind" "$kind-cli" -n "$db" dbsize)
      if [[ "$n" != 0 ]]; then
        echo "keys db$db $n"
        any=1
      fi
    done
    ((any == 1)) || echo "keys all dbs 0"
    ;;
  esac
}

cmd_task() {
  local kind=${1:-} label=${2:?label required} url log before slow0=0 sampler="" ec=0 logs=$KXED_BENCH_AWS_LOG_DIR
  db_kind_valid "$kind"
  shift 2
  url=$(task_url "$kind")
  log="$logs/$label.log"
  cmd_pids
  cmd_ena "$label-before" >"$logs/ena-$label.txt"
  before=$(docker logs "kxed-bench-$kind" 2>&1 | wc -l)
  if [[ "$kind" == mysql ]]; then
    slow0=$(docker exec kxed-bench-mysql stat -c %s /var/lib/mysql/slow.log)
    lock_sample "$logs/locks-$label.txt" &
    sampler=$!
  fi
  echo "$label start $(now) ctl=$KXED_BENCH_AWS_CTL_DIR bin=$KXED_BENCH_SSH_BINARY_DIR"
  (cd "$KXED_BENCH_AWS_TMP_DIR" && KXED_BENCH_TASK_DATABASE_URL="$url" "$KXED_BENCH_AWS_CTL_DIR/kxed-task-orchestrator" "$@") >"$log" 2>&1 || ec=$?
  echo "$label EXIT=$ec $(now)"
  if [[ -n "$sampler" ]]; then
    kill "$sampler" || true
    wait "$sampler" 2>/dev/null || true
    docker exec kxed-bench-mysql tail -c "+$((slow0 + 1))" /var/lib/mysql/slow.log >"$logs/slow-$label.log"
    echo "slow_entries $(grep -c '^# Query_time' "$logs/slow-$label.log" || true) lock_samples $(grep -c '^SAMPLE' "$logs/locks-$label.txt" || true) lock_wait_rows $(grep -vc '^SAMPLE' "$logs/locks-$label.txt" || true)"
  fi
  cmd_ena "$label-after" >>"$logs/ena-$label.txt"
  docker logs "kxed-bench-$kind" 2>&1 | tail -n "+$((before + 1))" >"$logs/dblog-$label.log"
  tail -1 "$log"
  { grep '^TASK_CLEANUP' "$log" | grep -o 'remaining_records_or_keys=[0-9]*' | sort | uniq -c; } || true
  task_residue "$kind"
  echo "server log ERROR lines this run: $(grep -ci error "$logs/dblog-$label.log" || true)"
  return "$ec"
}

# 单项失败不中断批次，结束时列出失败项并以非零退出。
cmd_batch() {
  local tag=${1:-cur} failed=() kind r kinds
  read -r -a kinds <<<"${KXED_BENCH_AWS_DB_KINDS:-pg mysql redis valkey}"
  for kind in "${kinds[@]}"; do
    db_kind_valid "$kind"
    if [[ "$kind" == pg || "$kind" == mysql ]]; then require_db_password; fi
  done
  echo "BATCH START $(now)"
  cmd_single all "single-$tag" || failed+=("single-$tag")
  cmd_multi "gates-$tag" gates || failed+=("gates-$tag")
  cmd_multi "http-$tag" gates --http-control || failed+=("http-$tag")
  cmd_multi "net-$tag" gates --network-control || failed+=("net-$tag")
  KXED_BENCH_AWS_IDLE_SECS=0 cmd_single one "chan-$tag" --channel-control || failed+=("chan-$tag")
  cmd_multi "orch-$tag" orch || failed+=("orch-$tag")
  for r in $(seq 1 "${KXED_BENCH_AWS_RESIDENT_REPS:-3}"); do
    cmd_multi "resident-$tag-$r" resident || failed+=("resident-$tag-$r")
  done
  cmd_multi "event-$tag" event || failed+=("event-$tag")
  cmd_multi "dispatch-$tag" dispatch || failed+=("dispatch-$tag")
  for kind in "${kinds[@]}"; do
    cmd_db up "$kind"
    cmd_task "$kind" "$kind-$tag" || failed+=("$kind-$tag")
    cmd_db down "$kind"
    echo "$kind down $(now)"
  done
  echo "BATCH DONE $(now)"
  ((${#failed[@]} == 0)) || die "failed: ${failed[*]}"
}
