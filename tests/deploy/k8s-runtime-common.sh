#!/usr/bin/env bash

runtime_repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
runtime_context="${KXED_TEST_DEPLOY_RUNTIME_CONTEXT:-}"
runtime_protocol_options=()
runtime_metrics_port=9090
runtime_split=0
runtime_forward_pid=""
runtime_forward_log=""

runtime_require_command() {
  if ! command -v "$1" >/dev/null 2>&1; then
    echo "FAIL: required command not found: $1" >&2
    exit 1
  fi
}

runtime_kube() {
  kubectl --context "$runtime_context" "$@"
}

runtime_require_environment() {
  if [[ "$runtime_context" != kind-* ]]; then
    echo "FAIL: KXED_TEST_DEPLOY_RUNTIME_CONTEXT must name an explicit kind context" >&2
    exit 1
  fi
  runtime_require_command docker
  runtime_require_command kubectl
  runtime_require_command cargo
  cd "$runtime_repo_root" || exit 1
}

runtime_wait_rollouts() {
  local deployment
  for deployment in $(runtime_kube -n kxed get deployment \
    -l app.kubernetes.io/name=kxed-example-full-backend \
    -o jsonpath='{range .items[*]}{.metadata.name}{"\n"}{end}'); do
    runtime_kube -n kxed rollout status "deployment/$deployment" --timeout=180s
  done
}

runtime_fabric_topology_ready() {
  local expected_nodes expected_sessions replicas pods actual_nodes metrics pod ready deleting
  expected_nodes=0
  replicas="$(runtime_kube -n kxed get deployment \
    -l app.kubernetes.io/name=kxed-example-full-backend \
    -o jsonpath='{range .items[*]}{.spec.replicas}{"\n"}{end}')" || return 1
  while IFS= read -r replica_count; do
    [[ -n "$replica_count" ]] || continue
    expected_nodes=$((expected_nodes + replica_count))
  done <<<"$replicas"
  [[ "$expected_nodes" -gt 0 ]] || return 1
  expected_sessions=$((expected_nodes - 1))
  pods="$(runtime_kube -n kxed get pod \
    -l app.kubernetes.io/name=kxed-example-full-backend \
    -o jsonpath='{range .items[*]}{.metadata.name}{"|"}{.metadata.deletionTimestamp}{"|"}{range .status.conditions[?(@.type=="Ready")]}{.status}{end}{"\n"}{end}')" || return 1
  actual_nodes=0
  while IFS='|' read -r pod deleting ready; do
    [[ -n "$pod" ]] || continue
    [[ -z "$deleting" && "$ready" == "True" ]] || continue
    actual_nodes=$((actual_nodes + 1))
    metrics="$(runtime_kube -n kxed exec "pod/$pod" -- \
      curl --fail --silent "http://127.0.0.1:$runtime_metrics_port/metrics")" || return 1
    grep -qx "kxed_fabric_live_nodes $expected_nodes" <<<"$metrics" || return 1
    grep -qx "kxed_fabric_sessions $expected_sessions" <<<"$metrics" || return 1
  done <<<"$pods"
  [[ "$actual_nodes" -eq "$expected_nodes" ]]
}

runtime_dump_fabric_diagnostics() {
  local pod
  for pod in $(runtime_kube -n kxed get pod \
    -l app.kubernetes.io/name=kxed-example-full-backend -o name); do
    echo "DIAGNOSTICS: $pod Fabric metrics" >&2
    runtime_kube -n kxed exec "$pod" -- \
      curl --fail --silent "http://127.0.0.1:$runtime_metrics_port/metrics" 2>&1 | \
      grep -E '^(kxed_ready|kxed_fabric_|kxed_presence_|kxed_task_)' >&2 || true
    echo "DIAGNOSTICS: $pod logs" >&2
    runtime_kube -n kxed logs "$pod" --tail=100 >&2 || true
  done
}

runtime_wait_fabric_topology() {
  local attempt
  for ((attempt = 1; attempt <= 90; attempt += 1)); do
    if runtime_fabric_topology_ready 2>/dev/null; then
      return 0
    fi
    sleep 2
  done
  echo "FAIL: Fabric full mesh did not converge within 180 seconds" >&2
  runtime_dump_fabric_diagnostics
  return 1
}

runtime_stop_management_forward() {
  if [[ -n "$runtime_forward_pid" ]]; then
    kill "$runtime_forward_pid" 2>/dev/null || true
    wait "$runtime_forward_pid" 2>/dev/null || true
    runtime_forward_pid=""
  fi
  if [[ -n "$runtime_forward_log" ]]; then
    rm -f "$runtime_forward_log"
    runtime_forward_log=""
  fi
}

# 每个 overlay 都把 /readyz 等运维路径从 8080 移到 9090，且 9090 不经任何 Service 暴露。
runtime_forward_management() {
  local deployment="$1" attempt port
  runtime_forward_log="$(mktemp)"
  trap runtime_stop_management_forward EXIT
  runtime_kube -n kxed port-forward --address 127.0.0.1 "deployment/$deployment" :9090 \
    >"$runtime_forward_log" 2>&1 &
  runtime_forward_pid=$!
  for ((attempt = 1; attempt <= 30; attempt += 1)); do
    port="$(sed -n 's/^Forwarding from 127\.0\.0\.1:\([0-9][0-9]*\) -> 9090$/\1/p' "$runtime_forward_log")"
    if [[ -n "$port" ]]; then
      runtime_protocol_options+=(--management-host 127.0.0.1 --management-port "$port")
      return 0
    fi
    kill -0 "$runtime_forward_pid" 2>/dev/null || break
    sleep 1
  done
  echo "FAIL: kubectl port-forward to $deployment:9090 did not start" >&2
  cat "$runtime_forward_log" >&2
  return 1
}

runtime_prepare() {
  runtime_require_environment
  runtime_wait_rollouts
  runtime_protocol_options=()
  runtime_split=0
  local public_deployment=kxed
  if runtime_kube -n kxed get deployment/kxed-background >/dev/null 2>&1; then
    runtime_split=1
    runtime_protocol_options+=(--public-only)
    public_deployment=kxed-public
  fi
  runtime_wait_fabric_topology
  runtime_forward_management "$public_deployment"
}

runtime_kind_node_address() {
  local nodes count
  nodes="$(runtime_kube get nodes \
    -o jsonpath='{range .items[*]}{.metadata.name}{"\n"}{end}')"
  count="$(awk 'NF { count++ } END { print count + 0 }' <<<"$nodes")"
  if [[ "$count" -ne 1 ]]; then
    echo "FAIL: runtime smoke requires one kind node" >&2
    return 1
  fi
  docker inspect --format '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' "$nodes"
}

runtime_run_protocol_smoke() {
  local host="$1"
  local http_port="$2"
  local tcp_port="$3"
  local udp_port="$4"
  local key_file status
  # 受保护路由只认 kxed-resources 里 auth.toml 的签名密钥，smoke 用同一把密钥签发 token。
  key_file="$(mktemp)"
  runtime_kube -n kxed get secret kxed-resources -o jsonpath='{.data.auth\.toml}' |
    base64 --decode |
    sed -n 's/^secret = "\(.*\)"$/\1/p' >"$key_file"
  status=0
  cargo xtask protocol-smoke \
    --jwt-key-file "$key_file" \
    --host "$host" \
    "${runtime_protocol_options[@]}" \
    --public-metrics-denied \
    --http-port "$http_port" \
    --tcp-port "$tcp_port" \
    --udp-port "$udp_port" || status=$?
  rm -f "$key_file"
  return "$status"
}

runtime_check_private_metrics() {
  local metrics_deployment private_metrics
  metrics_deployment=kxed
  if [[ "$runtime_split" -ne 0 ]]; then
    metrics_deployment=kxed-public
  fi
  private_metrics="$(runtime_kube -n kxed exec "deployment/$metrics_deployment" -- \
    curl --fail --silent "http://127.0.0.1:$runtime_metrics_port/metrics")"
  runtime_assert_private_metrics "$private_metrics" "$runtime_split"
  if [[ "$runtime_split" -ne 0 ]]; then
    runtime_check_background_spread
  fi
}

# 容器里每个 Pod 的主进程 PID 都是 1，响应头的 mapper PID 数分不出 Pod；改查每个 background Pod 自己的 Task 启动计数。
runtime_check_background_spread() {
  local pod started workers=0
  for pod in $(runtime_kube -n kxed get pod \
    -l app.kubernetes.io/name=kxed-example-full-backend,app.kubernetes.io/component=background \
    -o jsonpath='{range .items[*]}{.metadata.name}{"\n"}{end}'); do
    started="$(runtime_kube -n kxed exec "pod/$pod" -- \
      curl --fail --silent "http://127.0.0.1:$runtime_metrics_port/metrics" |
      sed -n 's/^kxed_task_start_total{mode="normal",trigger="now"} //p')"
    if [[ -z "$started" || "$started" -le 0 ]]; then
      echo "FAIL: background Pod $pod ran no child Task (kxed_task_start_total normal now = ${started:-missing})" >&2
      return 1
    fi
    workers=$((workers + 1))
  done
  if [[ "$workers" -lt 2 ]]; then
    echo "FAIL: split overlay has $workers background Pod(s), expected at least 2" >&2
    return 1
  fi
  echo "PASS: all $workers background Pods executed child Tasks"
}

# cookie 名只在 image 基础层 session.toml 里；Secret overlay 覆盖或替换了基础层时回落到框架默认名。
runtime_check_config_layer() {
  local deployment headers
  deployment=kxed
  if [[ "$runtime_split" -ne 0 ]]; then
    deployment=kxed-public
  fi
  # ingress 与 gateway-api overlay 按转发头取限流 key，绕过代理的 Pod 内请求要自带来源地址。
  headers="$(runtime_kube -n kxed exec "deployment/$deployment" -- \
    curl --fail --silent --header 'X-Forwarded-For: 127.0.0.1' --output /dev/null --dump-header - "http://127.0.0.1:8080/plugins")"
  if ! grep -qi '^set-cookie: kxed_full_backend=' <<<"$headers"; then
    echo "FAIL: Deployment/$deployment did not load the image config base layer session cookie name" >&2
    printf '%s\n' "$headers" | grep -i '^set-cookie:' | sed 's/=.*/=<redacted>/' >&2 || true
    return 1
  fi
  echo "PASS: Deployment/$deployment runs with the image config base layer under the Secret overlay"
}

runtime_http_ok() {
  curl --silent --fail --output /dev/null --max-time 5 "http://$1:$2/plugins"
}

# controller 到 Pod 的上游连接按 20s 空闲回收；已建立的连接不受 NetworkPolicy 约束，所以先静置超过这个时间再探测新连接。
runtime_check_http_ingress_label() {
  local namespace="$1" host="$2" port="$3" attempt
  runtime_kube label namespace "$namespace" kxed.io/http-ingress- >/dev/null
  sleep 30
  if runtime_http_ok "$host" "$port"; then
    runtime_kube label namespace "$namespace" kxed.io/http-ingress=true --overwrite >/dev/null
    echo "FAIL: HTTP still reached the Pods after removing kxed.io/http-ingress from namespace/$namespace" >&2
    return 1
  fi
  runtime_kube label namespace "$namespace" kxed.io/http-ingress=true --overwrite >/dev/null
  for ((attempt = 1; attempt <= 30; attempt += 1)); do
    if runtime_http_ok "$host" "$port"; then
      echo "PASS: namespace/$namespace reaches the Pods only with kxed.io/http-ingress=true"
      return 0
    fi
    sleep 2
  done
  echo "FAIL: HTTP did not recover after restoring kxed.io/http-ingress on namespace/$namespace" >&2
  return 1
}

runtime_require_metric_line() {
  if ! grep -q -- "$1" <<<"$2"; then
    echo "FAIL: private Pod metrics lack a line matching: $1" >&2
    return 1
  fi
}

# 第二个参数非 0 表示 split overlay：public Pod 不应运行 Task 或接受 Cron occurrence。
runtime_assert_private_metrics() {
  local metrics="$1" split="$2" pattern
  for pattern in \
    '^kxed_ready' \
    '^kxed_connection_registry_entries' \
    '^kxed_fabric_sessions' \
    '^kxed_fabric_live_nodes' \
    '^kxed_task_scheduled_items' \
    '^kxed_task_start_total' \
    '^kxed_task_ready_items' \
    '^kxed_task_cron_occurrence_total'; do
    runtime_require_metric_line "$pattern" "$metrics" || return 1
  done
  if [[ "$split" -ne 0 ]]; then
    runtime_require_metric_line '^kxed_task_running_items 0$' "$metrics" || return 1
    runtime_require_metric_line '^kxed_task_cron_occurrence_total{outcome="accepted"} 0$' "$metrics" || return 1
  fi
}

runtime_ready_app_pod() {
  local pods pod deleting ready selected count
  pods="$(runtime_kube -n kxed get pod \
    -l app.kubernetes.io/name=kxed-example-full-backend,app.kubernetes.io/component=app \
    -o jsonpath='{range .items[*]}{.metadata.name}{"|"}{.metadata.deletionTimestamp}{"|"}{range .status.conditions[?(@.type=="Ready")]}{.status}{end}{"\n"}{end}')" || return 1
  selected=""
  count=0
  while IFS='|' read -r pod deleting ready; do
    [[ -n "$pod" ]] || continue
    if [[ -z "$deleting" && "$ready" == "True" ]]; then
      selected="$pod"
      count=$((count + 1))
    fi
  done <<<"$pods"
  [[ "$count" -eq 1 ]] || return 1
  printf '%s\n' "$selected"
}

runtime_service_points_to_app() {
  local service="$1"
  local app_pod="$2"
  local selector endpoints kind pod ready terminating count
  selector="$(runtime_kube -n kxed get service "$service" \
    -o jsonpath='{.spec.selector.app\.kubernetes\.io/component}')" || return 1
  [[ "$selector" == "app" ]] || return 1
  endpoints="$(runtime_kube -n kxed get endpointslice \
    -l "kubernetes.io/service-name=$service" \
    -o jsonpath='{range .items[*].endpoints[*]}{.targetRef.kind}{"|"}{.targetRef.name}{"|"}{.conditions.ready}{"|"}{.conditions.terminating}{"\n"}{end}')" || return 1
  count=0
  while IFS='|' read -r kind pod ready terminating; do
    [[ -n "$pod" ]] || continue
    [[ "$kind" == "Pod" && "$pod" == "$app_pod" && "$ready" == "true" ]] || return 1
    [[ -z "$terminating" || "$terminating" == "false" ]] || return 1
    count=$((count + 1))
  done <<<"$endpoints"
  [[ "$count" -eq 1 ]]
}

runtime_wait_app_endpoints() {
  local attempt app_pod service ready
  for ((attempt = 1; attempt <= 90; attempt += 1)); do
    ready=true
    app_pod="$(runtime_ready_app_pod 2>/dev/null)" || ready=false
    if [[ "$ready" == "true" ]]; then
      for service in kxed-http kxed-tcp kxed-udp; do
        if ! runtime_service_points_to_app "$service" "$app_pod" 2>/dev/null; then
          ready=false
          break
        fi
      done
    fi
    if [[ "$ready" == "true" ]]; then
      echo "PASS: every public EndpointSlice points only to ready app Pod $app_pod"
      return 0
    fi
    sleep 2
  done
  echo "FAIL: public EndpointSlices did not converge to the ready N=1 app" >&2
  runtime_kube -n kxed get pod,service,endpointslice -o wide >&2
  return 1
}
