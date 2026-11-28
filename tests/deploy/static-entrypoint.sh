# shellcheck shell=bash
# 由 static.sh source：image 不必构建就能证明 ENTRYPOINT 的分支，预检与启动拿到的是同一组全局选项。

entrypoint=examples/full-backend/entrypoint.sh
require_match '^COPY --chmod=0755 examples/full-backend/entrypoint\.sh /usr/local/bin/kxed-entrypoint$' examples/full-backend/Dockerfile
require_match '^ENTRYPOINT \["/usr/local/bin/kxed-entrypoint"\]$' examples/full-backend/Dockerfile
require_match '^app=/usr/local/bin/kxed-example-full-backend$' "$entrypoint"

entrypoint_dir="$(mktemp -d "${TMPDIR:-/tmp}/kxed-entrypoint.XXXXXX")"
sed "s|^app=.*|app=$entrypoint_dir/app|" "$entrypoint" >"$entrypoint_dir/entrypoint.sh"
# 假 binary 记下每次调用的参数；环境名 broken 的预检以 78 失败，用来证明预检失败时不启动。
cat >"$entrypoint_dir/app" <<'APP'
#!/bin/sh
echo "$*" >>"$(dirname "$0")/calls"
case " $* " in
  *" config check "*"--env broken "*) exit 78 ;;
esac
APP
chmod +x "$entrypoint_dir/app"

# 第一个参数是期望的调用序列，各次调用用 | 分隔；其余参数原样交给 ENTRYPOINT。
entrypoint_case() {
  local expected="$1"
  local actual
  shift
  : >"$entrypoint_dir/calls"
  sh "$entrypoint_dir/entrypoint.sh" "$@" >/dev/null 2>&1 || true
  actual="$(paste -s -d '|' "$entrypoint_dir/calls")"
  if [[ "$actual" != "$expected" ]]; then
    echo "FAIL: ENTRYPOINT with arguments [$*] ran [$actual], expected [$expected]" >&2
    exit 1
  fi
}

entrypoint_case 'config check|serve'
entrypoint_case 'config check|serve' serve
entrypoint_case 'config check --env staging|serve --env staging' serve --env staging
entrypoint_case 'config check --env staging|serve --env staging' --env staging
entrypoint_case 'config check --env staging -v|serve --env staging -v' --env staging serve -v
entrypoint_case 'config check --env=staging -vv|serve --env=staging -vv' --env=staging -vv
entrypoint_case 'config check --env broken' serve --env broken
entrypoint_case 'config check --env broken' --env broken
entrypoint_case '--env staging task list' --env staging task list
entrypoint_case 'task dead list --json' task dead list --json
entrypoint_case '--color never task list' --color never task list
entrypoint_case 'config show --env serve' config show --env serve
entrypoint_case '--help' --help
entrypoint_case 'serve --help' serve --help
entrypoint_case '-V' -V

# serve 以 64 拒绝 --json 与 --color：入口脚本在预检之前同样拒绝，一次调用都不发生。
entrypoint_refused() {
  local status=0
  : >"$entrypoint_dir/calls"
  sh "$entrypoint_dir/entrypoint.sh" "$@" >/dev/null 2>&1 || status=$?
  if [[ "$status" != 64 || -s "$entrypoint_dir/calls" ]]; then
    echo "FAIL: ENTRYPOINT with arguments [$*] exited $status after [$(paste -s -d '|' "$entrypoint_dir/calls")], expected 64 and no call" >&2
    exit 1
  fi
}

entrypoint_refused --color never
entrypoint_refused --env=staging --color=never
entrypoint_refused serve --json
entrypoint_refused --json --env staging serve

unlink "$entrypoint_dir/app"
unlink "$entrypoint_dir/entrypoint.sh"
unlink "$entrypoint_dir/calls"
rmdir "$entrypoint_dir"
echo "PASS: the full-backend ENTRYPOINT checks the configuration serve will use and runs commands unchecked"
