#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=tests/deploy/k8s-runtime-common.sh
source "$script_dir/k8s-runtime-common.sh"

runtime_prepare
# forwarded-headers component 只对带此标签的 namespace 放行 8080。
runtime_kube label namespace envoy-gateway-system kxed.io/http-ingress=true --overwrite
runtime_kube wait --for=condition=Accepted gatewayclass/kxed-envoy --timeout=180s

gateway_ready() {
  local accepted listeners name
  accepted="$(runtime_kube -n kxed get gateway kxed \
    -o jsonpath='{range .status.conditions[?(@.type=="Accepted")]}{.status}{end}')"
  [[ "$accepted" == "True" ]] || return 1
  listeners="$(runtime_kube -n kxed get gateway kxed \
    -o jsonpath='{range .status.listeners[*]}{.name}{" "}{range .conditions[?(@.type=="Programmed")]}{.status}{end}{"\n"}{end}')"
  [[ "$(awk '/ True$/ { count++ } END { print count + 0 }' <<<"$listeners")" -eq 3 ]] || return 1
  for name in http business-tcp business-udp; do
    grep -qx "$name True" <<<"$listeners" || return 1
  done
}

gateway_status_ready=false
for ((attempt = 1; attempt <= 90; attempt += 1)); do
  if gateway_ready 2>/dev/null; then
    gateway_status_ready=true
    break
  fi
  sleep 2
done
if [[ "$gateway_status_ready" != "true" ]]; then
  gateway_ready
  exit 1
fi

route_ready() {
  local resource="$1"
  local conditions required
  conditions="$(runtime_kube -n kxed get "$resource" \
    -o jsonpath='{range .status.parents[*].conditions[*]}{.type}{" "}{.status}{"\n"}{end}')"
  for required in Accepted ResolvedRefs; do
    grep -qx "$required True" <<<"$conditions" || return 1
  done
}

for resource in httproute/kxed-http tcproute/kxed-tcp udproute/kxed-udp; do
  route_status_ready=false
  for ((attempt = 1; attempt <= 90; attempt += 1)); do
    if route_ready "$resource" 2>/dev/null; then
      route_status_ready=true
      break
    fi
    sleep 2
  done
  if [[ "$route_status_ready" != "true" ]]; then
    route_ready "$resource"
    exit 1
  fi
done

policy_accepted() {
  [[ "$(runtime_kube -n kxed get "$1" \
    -o jsonpath='{range .status.ancestors[*].conditions[?(@.type=="Accepted")]}{.status}{end}')" == "True" ]]
}

for policy in clienttrafficpolicy/kxed-client-keepalive backendtrafficpolicy/kxed-backend-idle; do
  policy_ready=false
  for ((attempt = 1; attempt <= 90; attempt += 1)); do
    if policy_accepted "$policy" 2>/dev/null; then
      policy_ready=true
      break
    fi
    sleep 2
  done
  if [[ "$policy_ready" != "true" ]]; then
    echo "FAIL: $policy is not Accepted" >&2
    exit 1
  fi
done

find_proxy_service() {
  local services count
  services="$(runtime_kube -n envoy-gateway-system get service \
    -l gateway.envoyproxy.io/owning-gateway-name=kxed,gateway.envoyproxy.io/owning-gateway-namespace=kxed \
    -o jsonpath='{range .items[*]}{.metadata.name}{"\n"}{end}')"
  count="$(awk 'NF { count++ } END { print count + 0 }' <<<"$services")"
  [[ "$count" -eq 1 ]] || return 1
  printf '%s\n' "$services"
}

proxy_service=""
for ((attempt = 1; attempt <= 90; attempt += 1)); do
  if proxy_service="$(find_proxy_service 2>/dev/null)"; then
    break
  fi
  sleep 2
done
if [[ -z "$proxy_service" ]]; then
  find_proxy_service
  exit 1
fi

node_port() {
  local name="$1"
  runtime_kube -n envoy-gateway-system get service "$proxy_service" \
    -o "jsonpath={.spec.ports[?(@.name==\"$name\")].nodePort}"
}

node_address="$(runtime_kind_node_address)"
http_port="$(node_port http-80)"
tcp_port="$(node_port tcp-9443)"
udp_port="$(node_port udp-9444)"
for value in "$node_address" "$http_port" "$tcp_port" "$udp_port"; do
  if [[ -z "$value" ]]; then
    echo "FAIL: generated Envoy NodePort address is incomplete" >&2
    exit 1
  fi
done

if ! runtime_run_protocol_smoke "$node_address" "$http_port" "$tcp_port" "$udp_port"; then
  runtime_dump_fabric_diagnostics
  exit 1
fi
runtime_check_private_metrics
runtime_check_config_layer
if [[ "${KXED_TEST_DEPLOY_LABEL_CHECK:-0}" == "1" ]]; then
  runtime_check_http_ingress_label envoy-gateway-system "$node_address" "$http_port"
fi

echo "PASS: Envoy Gateway accepted every Route and carried HTTP, WebSocket, TCP and UDP"
