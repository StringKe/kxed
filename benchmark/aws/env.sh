# shellcheck shell=bash
# run.sh 与 report.sh 共用的配置。每个值都可由同名环境变量覆盖，默认值对应 benchmark/README.md 的参考环境。

export KXED_BENCH_LAUNCHER="${KXED_BENCH_LAUNCHER:-ssh}"
export KXED_BENCH_SSH_HOSTS="${KXED_BENCH_SSH_HOSTS:-10.50.0.11,10.50.0.12,10.50.0.13,10.50.0.14,10.50.0.15,10.50.0.16,10.50.0.17,10.50.0.18,10.50.0.19,10.50.0.20}"
export KXED_BENCH_SSH_USER="${KXED_BENCH_SSH_USER:-ec2-user}"
export KXED_BENCH_SSH_BINARY_DIR="${KXED_BENCH_SSH_BINARY_DIR:-/data/kxed-bin}"
export KXED_BENCH_SHARED_DIR="${KXED_BENCH_SHARED_DIR:-/data/kxed-shared}"
# 控制机上直接运行的 kxed-saturate、kxed-surfaces 与 deploy 模板同一 glibc 配置；launcher 拉起的进程由 launcher 设置。
export MALLOC_ARENA_MAX="${MALLOC_ARENA_MAX:-2}"

: "${KXED_BENCH_AWS_CTL_HOST:=10.50.0.10}"
: "${KXED_BENCH_AWS_CTL_DIR:=/data/kxed-ctl}"
: "${KXED_BENCH_AWS_SUBNET:=10.50.0.0/24}"
: "${KXED_BENCH_AWS_SSH_KEY:=$HOME/.ssh/kxed-bench-ctl}"
: "${KXED_BENCH_AWS_LOG_DIR:=/data/kxed-runlogs}"
: "${KXED_BENCH_AWS_TMP_DIR:=/data/kxed-tmp}"
: "${KXED_BENCH_AWS_DB_DIR:=/data/kxed-db}"
: "${KXED_BENCH_AWS_STATE_DIR:=/data/kxed-db-state}"
: "${KXED_BENCH_AWS_TRASH_DIR:=/data/.trash}"
: "${KXED_BENCH_AWS_ENA_IFACE:=ens5}"
: "${KXED_BENCH_AWS_IDLE_SECS:=30}"
: "${KXED_BENCH_AWS_PID_STEP:=300000}"
: "${KXED_BENCH_AWS_DB_NAME:=kxed_bench}"
: "${KXED_BENCH_AWS_PG_IMAGE:=postgres:18.6-alpine}"
: "${KXED_BENCH_AWS_MYSQL_IMAGE:=mysql:8.4.11}"
: "${KXED_BENCH_AWS_REDIS_IMAGE:=redis:8.10.1-alpine}"
: "${KXED_BENCH_AWS_VALKEY_IMAGE:=valkey/valkey:9.0.4-alpine}"

# shellcheck disable=SC2034 # hosts 由 source 本文件的脚本使用
IFS=, read -r -a hosts <<<"$KXED_BENCH_SSH_HOSTS"

die() {
  echo "FAIL: $*" >&2
  exit 2
}

stamp() {
  date -u +%H%M%S
}

now() {
  date -u +%T
}

# 只有 PostgreSQL 与 MySQL 需要口令；Redis 与 Valkey 只绑定内网地址，不设口令。
require_db_password() {
  : "${KXED_BENCH_AWS_DB_PASSWORD:?KXED_BENCH_AWS_DB_PASSWORD must be set for PostgreSQL and MySQL}"
  export KXED_BENCH_AWS_DB_PASSWORD
}

db_kind_valid() {
  case "$1" in
  pg | mysql | redis | valkey) ;;
  *) die "unknown database kind: $1 (pg|mysql|redis|valkey)" ;;
  esac
}
