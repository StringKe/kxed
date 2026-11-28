#!/usr/bin/env bash
# 把 run.sh 产出的日志汇总成验收记录使用的表格行；只读日志，可在控制机或本机运行，需要 jq。
set -euo pipefail

# shellcheck source=benchmark/aws/env.sh
source "$(dirname "${BASH_SOURCE[0]}")/env.sh"

usage() {
  cat >&2 <<'EOF'
usage: report.sh <command> [args]
  single <dir>            单实例 B/F 指标的均值、最小值、最大值（run.sh single all 的日志目录）
  task <log>              Task 矩阵：固定批次、稳态、阶段、图阶段与空闲
  event <log>             Event 传播与纯计算表格行
  dispatch <log>          dispatch 对照表格行
  dispatch-n1 <log>...    轻量 dispatch N=1 各轮样本与中位数
  ena <ena file>...       每台机器每个 ENA 计数的非零增量
  mysql <label>           一次 MySQL Task 运行的 slow log 与行锁等待汇总
EOF
}

# $1 行首 ID，$2 字段正则；每个日志取第一处匹配的数值。
single_values() {
  local f
  for f in "$single_dir"/*.log; do
    { grep -m1 -E "^$1 " "$f" | grep -oE "$2" | awk 'NR == 1' | grep -oE '[0-9.]+(e[+-]?[0-9]+)?$'; } || true
  done
}

single_show() {
  single_values "$1" "$2" | awk -v n="$3" '{v=$1+0; s+=v; c++; if(c==1||v<mn)mn=v; if(c==1||v>mx)mx=v}
    END{if (c == 0) {printf "%s n=0\n", n} else {printf "%s n=%d mean=%.4f min=%.4f max=%.4f\n", n, c, s/c, mn, mx}}'
}

cmd_single() {
  single_dir=${1:?log directory required}
  compgen -G "$single_dir/*.log" >/dev/null || die "no logs in $single_dir"
  single_show B0 'host_round_trip=[0-9.e+]+' B0
  single_show B1 '^B1 [0-9.e+]+' B1
  single_show B2 '^B2 [0-9.e+]+' B2
  single_show B3 '^B3 [0-9.e+]+' B3
  single_show B4 'latency=[0-9.]+' B4_latency_us
  single_show F1 'rate=[0-9.e+]+' F1
  single_show F1d 'rate=[0-9.e+]+' F1d
  single_show F2 'admit=[0-9.e+]+' F2_admit
  single_show F2 'cancel=[0-9.e+]+' F2_cancel
  single_show F2 'due_latency=[0-9.]+' F2_due_us
  single_show F3 'rate=[0-9.e+]+' F3
  { grep -h 'max_in_flight' "$single_dir"/*.log | grep -oE 'max_in_flight=[0-9]+' | sort | uniq -c; } || true
  { grep -hc 'GATES PASS' "$single_dir"/*.log | sort | uniq -c; } || true
}

task_lines() {
  { grep "^$1 " "$task_log" || true; } | cut -d' ' -f2-
}

cmd_task() {
  task_log=${1:?task log required}
  {
    task_lines TASK_SAMPLE | jq -c '{k:"sample", v:.}'
    task_lines TASK_SUSTAINED | jq -c '{k:"sus", v:.}'
    task_lines TASK_SCALE | jq -c '{k:"scale", v:.}'
    task_lines TASK_IDLE | jq -c '{k:"idle", v:.}'
  } | jq -rs -f "$(dirname "${BASH_SOURCE[0]}")/task_table.jq"
  { grep '^TASK_CLEANUP' "$task_log" | grep -o 'remaining_records_or_keys=[0-9]*' | sort | uniq -c; } || true
  echo "storage_error_lines $(grep -cE 'operation="[a-z_]+"' "$task_log" || true)"
  tail -1 "$task_log"
}

cmd_event() {
  awk '/^EVENT_RESULT \{/ { buf[n++] = substr($0, 14); next }
       /^EVENT_(MEDIAN|COMPUTE_MEDIAN) / { m = "compute"; if (match($0, /"mode":"[a-z_]+"/)) m = substr($0, RSTART + 8, RLENGTH - 9);
         for (i = 0; i < n; i++) print "{\"tag\":\"" m "\"," substr(buf[i], 2); n = 0 }' "${1:?event log required}" | jq -rs '
def med: sort | if length%2==1 then .[(length-1)/2] else (.[length/2-1]+.[length/2])/2 end;
def r(n): . * pow(10;n) | round / pow(10;n) | tostring;
def fmt: round | tostring | [scan("[0-9]")] | reverse | [foreach .[] as $d ({i:0}; {i:(.i+1), d:$d}; (if .i>1 and (.i-1)%3==0 then .d+"," else .d end))] | reverse | join("");
map(select(.repetition>=1)) | map(. + {pub: (if .tag=="single_publisher" then "single" elif .tag=="compute" then "compute" else "all" end)})
| group_by([.pub, .payload_bytes, .n])
| map({pub: .[0].pub, p: .[0].payload_bytes, n: .[0].n, ev: .[0].attempted, cb: .[0].callbacks,
       eps: (map(.events_per_second)|med), cps: (map(.callbacks_per_second)|med),
       comp: (map(.callbacks_per_second)|med), done: .[0].computations,
       l50: (map(.latency_p50_us)|med), l95: (map(.latency_p95_us)|med), l99: (map(.latency_p99_us)|med),
       c50: (map(.completion_p50_us)|med), c95: (map(.completion_p95_us)|med), c99: (map(.completion_p99_us)|med),
       cpu: (map(.cpu_percent)|med), rss: (map(.peak_rss_bytes)|max/1048576)}) as $g
| $g[] as $x | ($g[] | select(.pub==$x.pub and .p==$x.p and .n==1)) as $b
| if $x.pub=="compute" then
    "| \($x.n) | \($x.done|fmt) | \($x.comp|r(2)) | \($x.comp/$b.comp|r(3)) | \($x.c50/1000|r(1)) / \($x.c95/1000|r(1)) / \($x.c99/1000|r(1)) | \($x.cpu|r(1)) | \($x.rss|r(2)) |"
  else
    "| \($x.pub) \($x.p) | \($x.n) | \($x.ev|fmt) / \($x.cb|fmt) | \($x.eps|fmt) | \($x.eps/$b.eps|r(3)) | \($x.cps|fmt) | \($x.cps/$b.cps|r(3)) | \($x.l50) / \($x.l95) / \($x.l99) | \($x.cpu|r(1)) | \($x.rss|r(2)) |"
  end'
}

dispatch_samples() {
  { grep '^DISPATCH_SAMPLE {' "$1" || true; } | cut -d' ' -f2-
}

cmd_dispatch() {
  dispatch_samples "${1:?dispatch log required}" | jq -rs '
def med: sort | if length%2==1 then .[(length-1)/2] else (.[length/2-1]+.[length/2])/2 end;
def r(n): . * pow(10;n) | round / pow(10;n) | tostring;
map(select(.repetition>=1))
| group_by([.compute, .mode, .threads_per_app, .nodes])
| map({c: .[0].compute, m: .[0].mode, t: .[0].threads_per_app, n: .[0].nodes,
       ps: (map(.per_second)|med), p50: (map(.p50_us)|med), p95: (map(.p95_us)|med), p99: (map(.p99_us)|med),
       cpu: (map(.cpu_seconds)|med), rss: (map(.peak_rss_bytes)|max/1048576),
       w: (map([.workers[].completed]|tostring)|unique|join(" ; "))}) as $g
| $g[] as $x
| ([$g[] | select(.c==$x.c and .m==$x.m and .t==$x.t)] | min_by(.n)) as $b
| "| \(if $x.c then "compute" else "light" end) \($x.m) | \($x.t) | \($x.n) | \($x.ps|r(2)) | \($x.ps/$b.ps|r(3)) | \($x.p50/1000|r(3)) / \($x.p95/1000|r(3)) / \($x.p99/1000|r(3)) | \($x.cpu|r(3)) | \($x.rss|r(2)) | \($x.w) |"'
}

cmd_dispatch_n1() {
  local f
  (($# > 0)) || die "dispatch log required"
  for f in "$@"; do
    echo "== ${f##*/}"
    dispatch_samples "$f" | jq -rc 'select(.compute==false and .repetition>=1) | "\(.mode) n=\(.nodes) t=\(.threads_per_app) rep=\(.repetition) per_s=\(.per_second|round) cpu_s=\(.cpu_seconds) p50_us=\(.p50_us) p99_us=\(.p99_us)"' | sort
    { grep '^DISPATCH_MEDIAN' "$f" | grep '"compute":false'; } || true
    tail -1 "$f"
  done
}

cmd_ena() {
  local f
  (($# > 0)) || die "ena file required"
  for f in "$@"; do
    awk -v f="${f##*/}" '
      { host=$3; for (i=5; i<=NF; i++) { split($i, kv, ":"); key=host" "kv[1];
          if ($2 ~ /-before$/) b[key]=kv[2]; else a[key]=kv[2] } }
      END { n=0; for (k in a) { d=a[k]-b[k]; if (d != 0) { print f, k, d; n++ } } if (n==0) print f, "all zero" }' "$f"
  done
}

# slow log 与行锁采样里有二进制列值，按字节处理，避免 UTF-8 locale 下的多字节告警。
cmd_mysql() {
  local LC_ALL=C l=${1:?label required} slow locks
  export LC_ALL
  slow="$KXED_BENCH_AWS_LOG_DIR/slow-$l.log" locks="$KXED_BENCH_AWS_LOG_DIR/locks-$l.txt"
  echo "== $l slow log: entries=$(grep -c '^# Query_time' "$slow" || true)"
  awk '/^# Query_time/ { qt=$3; lt=$5; getline; while ($0 ~ /^(SET timestamp|use )/) getline;
         s=substr($0, 1, 48); n[s]++; t[s]+=qt; l[s]+=lt; if (qt>m[s]) m[s]=qt }
       END { for (s in n) printf "%5d sum_q=%.2fs max_q=%.2fs sum_lock=%.2fs  %s\n", n[s], t[s], m[s], l[s], s }' "$slow" | sort -rn
  awk '/^# Query_time/ { qt=$3; if (qt<0.5) a++; else if (qt<1) b++; else if (qt<2) c++; else d++ }
       END { printf "query_time buckets: 0.2-0.5s=%d 0.5-1s=%d 1-2s=%d >=2s=%d\n", a, b, c, d }' "$slow"
  awk -F'\t' '/^SAMPLE/ { cur=$0; total++; next } { w[cur]=1; rows++ }
       END { n=0; for (k in w) n++; printf "lock samples_total=%d samples_with_waits=%d wait_rows=%d\n", total, n, rows }' "$locks"
  awk -F'\t' '!/^SAMPLE/ { k=$4" "$5" req="$7" hold="$8" | waiter: "substr($9,1,40)" | blocker: "substr($10,1,40); c[k]++ }
       END { for (k in c) printf "%6d %s\n", c[k], k }' "$locks" | sort -rn | awk 'NR <= 8'
}

case "${1:-}" in
single) cmd_single "${@:2}" ;;
task) cmd_task "${@:2}" ;;
event) cmd_event "${@:2}" ;;
dispatch) cmd_dispatch "${@:2}" ;;
dispatch-n1) cmd_dispatch_n1 "${@:2}" ;;
ena) cmd_ena "${@:2}" ;;
mysql) cmd_mysql "${@:2}" ;;
*)
  usage
  exit 2
  ;;
esac
