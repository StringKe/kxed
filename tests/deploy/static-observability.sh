#!/usr/bin/env bash
# 由 static.sh source：告警规则与单测、Grafana dashboard、GitHub Actions workflow。

prometheus_image="prom/prometheus@sha256:5ce7540c3c00ef4ab0c9d2c995c6a5b9c421f44b4a115d97a2c7af3b1c21cbb0"
actionlint_image="rhysd/actionlint:1.7.12@sha256:b1934ee5f1c509618f2508e6eb47ee0d3520686341fec936f3b79331f9315667"

rule_files=()
while IFS= read -r file; do
  [[ "$file" == *.test.yaml ]] || rule_files+=("$file")
done < <(rg --files deploy/observability -g 'prometheus-*.yaml' | sort)
rule_tests=(deploy/observability/prometheus-*.test.yaml)
# 版本管理器的 shim 在未选版本时也能被 command -v 找到，只有能实际运行才算本机可用。
if promtool --version >/dev/null 2>&1; then
  promtool check rules "${rule_files[@]}"
  promtool test rules "${rule_tests[@]}"
  echo "PASS: promtool checked ${#rule_files[@]} rule files and ${#rule_tests[@]} rule test files"
elif [[ "${KXED_DEPLOY_DOCKER:-0}" == "1" ]]; then
  require_command docker
  docker run --rm \
    --entrypoint /bin/promtool \
    --volume "$PWD/deploy/observability:/etc/kxed-observability:ro" \
    --workdir /etc/kxed-observability \
    "$prometheus_image" \
    check rules "${rule_files[@]##*/}"
  docker run --rm \
    --entrypoint /bin/promtool \
    --volume "$PWD/deploy/observability:/etc/kxed-observability:ro" \
    --workdir /etc/kxed-observability \
    "$prometheus_image" \
    test rules "${rule_tests[@]##*/}"
  echo "PASS: promtool container checked ${#rule_files[@]} rule files and ${#rule_tests[@]} rule test files"
else
  skip_or_fail "promtool validation requires promtool or KXED_DEPLOY_DOCKER=1"
fi

cargo xtask yaml-parse deploy/observability/grafana-kxed.json
if rg -n '"uid": "[^$]' deploy/observability/grafana-kxed.json | rg -v '"uid": "kxed-overview"'; then
  echo "FAIL: dashboard panels must select the datasource through \${DS_PROMETHEUS}" >&2
  exit 1
fi
echo "PASS: Grafana dashboard parses and every panel uses the DS_PROMETHEUS input"

if actionlint -version >/dev/null 2>&1; then
  actionlint
  echo "PASS: actionlint"
elif [[ "${KXED_DEPLOY_DOCKER:-0}" == "1" ]]; then
  require_command docker
  docker run --rm \
    --volume "$PWD:/repo:ro" \
    --workdir /repo \
    "$actionlint_image" \
    -color
  echo "PASS: actionlint container"
else
  skip_or_fail "actionlint validation requires actionlint or KXED_DEPLOY_DOCKER=1"
fi
