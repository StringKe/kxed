#!/bin/sh
# 为 split 与 full-stack 演示拓扑生成或复用 secret 与叠加配置，部署机只需 POSIX sh 与 openssl。
# 已有密钥不覆盖、不回显，格式不对时原样保留并报错；目录 0700，文件 0644 供容器固定 UID 读取。
set -eu

case "${1:-}" in
  split | full-stack) topology=$1 ;;
  *)
    echo "usage: $0 split|full-stack" >&2
    exit 2
    ;;
esac
case $0 in
  */*) here=${0%/*} ;;
  *) here=. ;;
esac
dir=$here/$topology/secrets
umask 077

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

[ -d "$dir" ] || fail "$dir does not exist"
chmod 0700 "$dir"

# set -C 让 > 以独占方式创建：并发准备时先落盘者胜出，已有文件不被覆盖。
create_new() {
  target=$1
  shift
  [ -e "$target" ] && return 0
  generated=$("$@" 2>/dev/null) || fail "openssl could not generate ${target##*/}"
  (set -C && printf '%s\n' "$generated" >"$target") 2>/dev/null || [ -e "$target" ] || fail "cannot create ${target##*/}"
}

# 读出去掉首尾空白的单行内容；多行文件按格式错误处理，内容本身不进入任何输出。
read_single_line() {
  [ "$(($(wc -l <"$1")))" -le 1 ] || return 1
  value=
  read -r value <"$1" || [ -n "$value" ]
}

# 已有文件必须是 2×bytes 个十六进制字符；不存在时用 openssl 生成。
hex_secret() {
  path=$dir/$1
  create_new "$path" openssl rand -hex "$2"
  read_single_line "$path" && [ "${#value}" -eq $(($2 * 2)) ] \
    && [ -z "$(printf '%s' "$value" | tr -d '0-9a-fA-F')" ] \
    || fail "$1 must contain $(($2 * 2)) hexadecimal characters; existing secret was preserved"
  chmod 0644 "$path"
}

# 已有文件必须是单行标准 base64，解码后至少 $3 字节；不存在时用 $2 字节随机数生成，-A 让输出不折行。
base64_secret() {
  path=$dir/$1
  create_new "$path" sh -c "openssl rand $2 | openssl base64 -A"
  read_single_line "$path" && [ -n "$value" ] && [ $((${#value} % 4)) -eq 0 ] \
    && [ -z "$(printf '%s' "$value" | tr -d 'A-Za-z0-9+/=')" ] \
    && [ "$(($(printf '%s' "$value" | openssl base64 -d -A 2>/dev/null | wc -c)))" -ge "$3" ] \
    || fail "$1 must contain a standard base64 key of at least $3 bytes; existing secret was preserved"
  chmod 0644 "$path"
}

# 先写同目录的临时文件再 mv，读方只会看到旧内容或完整的新内容。
write_config() {
  staging=$dir/.$1.$$
  (set -C && printf '%s' "$2" >"$staging") || fail "cannot stage $1"
  chmod 0644 "$staging"
  mv -f "$staging" "$dir/$1"
}

hex_secret postgres_password 32
password=$value
url="postgres://kxed:$password@postgres:5432/kxed"
write_config tasks.toml "[storage]
url = \"$url\"
"
# 这些文件叠加在 image 基础层之上，基础层的连接池是按单连接 SQLite 设的。
write_config database.toml "url = \"$url\"
max_connections = 20
min_connections = 2
"
# app.key：session cookie 的密钥由它派生，无需单独生成。
base64_secret app_key 64 64
write_config app.toml "key = \"$value\"
"
write_config session.toml "[cookie]
secure = false
[cookie.protection]
mode = \"private\"
"
# full-backend 的 HS256 签名密钥（auth.jwt.secret）；原文件留给 smoke 签发 token。
base64_secret jwt_secret 48 32
write_config auth.toml "[jwt]
secret = \"$value\"
"

if [ "$topology" = split ]; then
  hex_secret fabric_psk 32
  fabric="psk = \"$value\"
"
  # 轮换时运维手工放入只用于接收的第二把钥，脚本不会自己创建它。
  if [ -e "$dir/fabric_psk_accept" ]; then
    hex_secret fabric_psk_accept 32
    fabric="${fabric}psk_accept = \"$value\"
"
  fi
  write_config fabric.toml "$fabric"
else
  hex_secret redis_password 32
  write_config redis.toml "url = \"redis://default:$value@redis:6379/0\"
"
fi

echo "PASS: $topology has persistent Task storage and shared application secrets"
