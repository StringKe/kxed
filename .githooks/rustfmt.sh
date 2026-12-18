#!/usr/bin/env bash
set -euo pipefail

label="$1"
tmp="$(mktemp -d)"
trap 'rm -rf -- "$tmp"' EXIT
tmp="$(cd "$tmp" && pwd -P)"

queue_blob() {
  local dest="$tmp/tree/$2"
  printf '%s\n' "$1" >> "$tmp/objects"
  printf '%s\0' "$2" >> "$tmp/files"
  printf '%s\0' "${dest%/*}" >> "$tmp/dirs"
}

while IFS=' ' read -r -d '' _ mode _ oid _; do
  IFS= read -r -d '' file
  [[ "$mode" == 100??? && "$file" == *.rs && "$file" != third_party/* ]] || continue
  queue_blob "$oid" "$file"
done
[[ -s "$tmp/files" ]] || exit 0

if ! formatter="$(rustup which rustfmt 2>/dev/null)" && ! formatter="$(command -v rustfmt)"; then
  echo "$label: 找不到 rustfmt，请为当前工具链安装 rustfmt。" >&2
  exit 1
fi

git ls-files --stage -z -- Cargo.toml '*/Cargo.toml' ':(exclude)third_party/**' |
  while IFS= read -r -d '' entry; do
    [[ "$entry" == 100???\ * ]] || continue
    oid="${entry#* }"
    queue_blob "${oid%% *}" "${entry#*$'\t'}"
  done

write_blobs() {
  local LC_ALL=C file kind size chunk
  while IFS= read -r -d '' file; do
    IFS=' ' read -r kind size <&3
    if [[ "$kind" != blob ]]; then
      printf '%s: 无法读取文件 %s。\n' "$label" "$file" >&2
      exit 1
    fi
    while (( size > 0 )); do
      IFS= read -r -d '' -n "$size" chunk <&3
      printf '%s' "$chunk"
      size=$((size - ${#chunk}))
      if (( size > 0 )); then
        printf '\0'
        size=$((size - 1))
      fi
    done > "$tmp/tree/$file"
    IFS= read -r _ <&3
  done
}

xargs -0 mkdir -p < "$tmp/dirs"
git --no-replace-objects cat-file --batch='%(objecttype) %(objectsize)' --buffer < "$tmp/objects" > "$tmp/blobs"
write_blobs < "$tmp/files" 3< "$tmp/blobs"

resolve_edition() {
  local dir="${1%/*}" manifest
  edition=2021
  while [[ "$dir" != "$tmp" ]]; do
    manifest="$dir/Cargo.toml"
    if [[ -f "$manifest" && ! -L "$manifest" ]]; then
      if [[ ! -f "$dir/.edition" ]]; then
        awk -F"[\"']" '/^[[:space:]]*edition[[:space:]]*=/ && length($2) == 4 && $2 ~ /^[0-9]+$/ {print $2; exit}' \
          "$manifest" > "$dir/.edition"
      fi
      if [[ -s "$dir/.edition" ]]; then
        IFS= read -r edition < "$dir/.edition"
        return
      fi
    fi
    dir="${dir%/*}"
  done
}

has_fuzz=0
failed=0
while IFS= read -r -d '' file; do
  [[ "$file" == *.rs ]] || continue
  source="$tmp/tree/$file"
  [[ "$file" != fuzz/* ]] || has_fuzz=1
  resolve_edition "$source"
  if [[ "$file" == *$'\n'* ]]; then
    if ! "$formatter" --edition "$edition" --config skip_children=true --check "$source" >/dev/null; then
      printf '%s: %q 未通过 rustfmt 检查。\n' "$label" "$file" >&2
      failed=1
    fi
    continue
  fi
  printf '%s\0' "$source" >> "$tmp/batch-$edition"
done < "$tmp/files"

for batch in "$tmp"/batch-*; do
  [[ -s "$batch" ]] || continue
  if ! xargs -0 -n 128 "$formatter" --edition "${batch##*-}" --config skip_children=true \
      --check --files-with-diff < "$batch" > "$tmp/mismatches"; then
    failed=1
    while IFS= read -r file; do
      printf '%s: %s 未通过 rustfmt 检查。\n' "$label" "${file#"$tmp/tree/"}" >&2
    done < "$tmp/mismatches"
  fi
done

if [[ "$failed" == 1 ]]; then
  echo '请修正列出的文件并重新暂存。推送前还需提交修正。' >&2
  if [[ "$has_fuzz" == 1 ]]; then
    echo 'fuzz 目录可运行 cargo fmt --manifest-path fuzz/Cargo.toml --all。' >&2
  fi
  exit 1
fi
