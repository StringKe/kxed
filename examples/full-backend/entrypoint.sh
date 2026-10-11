#!/bin/sh
# 必填密钥由部署注入，构建期预检不成立：启动服务前用部署注入后的同一份环境与同一组全局选项预检，失败时打印报告并以 78 退出。
# 运维命令与 --help、--version 不预检，stdout 只有命令结果，配置有误时离线命令仍可用；exec 让 kxed 进程成为 PID 1，直接收到 SIGTERM。
set -eu

app=/usr/local/bin/kxed-full-backend

# 与 binary 的分发同一判定：跳过全局选项及其取值，第一个词是命令词；没有命令词或命令词是 serve 时启动服务。
word=
at=0
index=0
value=0
for arg in "$@"; do
  index=$((index + 1))
  if [ "$value" = 1 ]; then
    value=0
    continue
  fi
  case "$arg" in
    --) break ;;
    --env | --color) value=1 ;;
    -h | --help | -V | --version) exec "$app" "$@" ;;
    -*) ;;
    *)
      if [ -z "$word" ]; then
        word=$arg
        at=$index
      fi
      ;;
  esac
done

case "$word" in
  '' | serve) ;;
  *) exec "$app" "$@" ;;
esac

# serve 不是 config check 的参数：去掉这个词，其余全局选项原样带进预检，预检与启动读同一个环境。
index=0
for arg in "$@"; do
  index=$((index + 1))
  if [ "$index" = 1 ]; then
    set --
  fi
  if [ "$index" != "$at" ]; then
    set -- "$@" "$arg"
  fi
done

"$app" config check "$@"
exec "$app" serve "$@"
