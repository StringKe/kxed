#!/usr/bin/env bash
set -euo pipefail

changes="$2"
target="${CARGO_TARGET_DIR:-target}"
[[ "$target" == /* ]] || target="$PWD/$target"
export CARGO_TARGET_DIR="$target/push-check"
cd "$1"

needs_all_targets() {
  local file="$1" dir="${1%/*}" name="${1##*/}" parent
  case "${file#"$2/"}" in
    Cargo.toml|tests/*|*/tests/*|*/tests.rs|*_tests.rs|*/tests_*.rs|*/tests_*/*|examples/*|benches/*|*/bench.rs|*_bench.rs)
      return 0 ;;
    *.rs) ;;
    *) return 1 ;;
  esac
  if [[ "$name" == mod.rs ]]; then
    name="${dir##*/}"
    dir="${dir%/*}"
  fi
  for parent in "$dir"/{mod,lib,main}.rs; do
    [[ -f "$parent" && "$parent" != "$file" ]] || continue
    if awk -v module="${name%.rs};" '
      /^#\[cfg.*[(, ]test[),]/ && !/not\(test\)/ { guarded = 1; next }
      guarded && /(^| )mod / && $NF == module { found = 1; exit }
      !/^#/ { guarded = 0 }
      END { exit !found }
    ' "$parent"; then
      return 0
    fi
  done
  return 1
}

owners() {
  local file dir record
  while IFS= read -r -d '' record; do
    IFS= read -r -d '' file
    case "$file" in
      tests/repo/fixtures/*) continue ;;
      *.md|docs/design/*.pen)
        case "$record" in
          ':100644 100644 '*|':000000 100644 '*|':100644 000000 '*) continue ;;
        esac ;;
      Cargo.toml|Cargo.lock|.cargo/config.toml|rust-toolchain.toml|third_party/*)
        printf 'Cargo.toml\0'
        continue ;;
      clients/Cargo.toml|clients/Cargo.lock)
        printf 'clients/Cargo.toml\0'
        continue ;;
      */Cargo.toml)
        if [[ ! -f "$file" ]]; then
          case "$file" in
            clients/*) printf 'clients/Cargo.toml\0' ;;
            fuzz/*) ;;
            *) printf 'Cargo.toml\0' ;;
          esac
          continue
        fi ;;
    esac
    dir="$file"
    while [[ "$dir" == */* ]]; do
      dir="${dir%/*}"
      [[ "$dir" != clients ]] || break
      if [[ -f "$dir/Cargo.toml" ]]; then
        printf '%s\0' "$dir/Cargo.toml"
        if needs_all_targets "$file" "$dir"; then
          printf '%s\0' "$dir/Cargo.toml" >> "$changes.all-targets"
        fi
        break
      fi
    done
  done < "$changes"
}

check_package() (
  local manifest="$1" channel owner
  if [[ "$manifest" == fuzz/Cargo.toml ]]; then
    channel="$(awk -F'"' '/^[[:space:]]*channel[[:space:]]*=/ {print $2; exit}' fuzz/rust-toolchain.toml)"
    unset CARGO_TARGET_DIR
    echo "pre-push: fuzz 使用 $channel 检查二进制和测试目标"
    rustup run "$channel" cargo check --locked --manifest-path "$manifest" --bins --tests
    exit
  fi
  local args=(check --locked --all-features)
  while IFS= read -r -d '' owner; do
    if [[ "$owner" == "$manifest" ]]; then
      args+=(--all-targets)
      break
    fi
  done < "$changes.all-targets"
  echo "pre-push: cargo ${args[*]} --manifest-path $manifest"
  cargo "${args[@]}" --manifest-path "$manifest"
)

: > "$changes.all-targets"
owners | LC_ALL=C sort -zu > "$changes.manifests"
root_metadata=0
client_metadata=0
root_checked=0
client_checked=0
while IFS= read -r -d '' manifest; do
  case "$manifest" in
    Cargo.toml) root_metadata=1; continue ;;
    clients/Cargo.toml) client_metadata=1; continue ;;
    clients/*) client_checked=1 ;;
    fuzz/*) ;;
    *) root_checked=1 ;;
  esac
  check_package "$manifest"
done < "$changes.manifests"

if [[ "$root_metadata" == 1 && "$root_checked" == 0 ]]; then
  echo 'pre-push: 校验根工作区清单与锁文件'
  cargo metadata --locked --format-version 1 > /dev/null
fi
if [[ "$client_metadata" == 1 && "$client_checked" == 0 ]]; then
  echo 'pre-push: 校验客户端工作区清单与锁文件'
  cargo metadata --locked --manifest-path clients/Cargo.toml --format-version 1 > /dev/null
fi
