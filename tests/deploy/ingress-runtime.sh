#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=tests/deploy/k8s-runtime-common.sh
source "$script_dir/k8s-runtime-common.sh"

runtime_prepare
# forwarded-headers component 只对带此标签的 namespace 放行 8080。
runtime_kube label namespace ingress-nginx kxed.io/http-ingress=true --overwrite
runtime_kube -n ingress-nginx rollout status \
  deployment/ingress-nginx-controller --timeout=180s

if [[ "$(runtime_kube get ingressclass nginx -o jsonpath='{.spec.controller}')" \
  != "k8s.io/ingress-nginx" ]]; then
  echo "FAIL: IngressClass/nginx is not owned by ingress-nginx" >&2
  exit 1
fi
if [[ "$(runtime_kube -n kxed get ingress kxed-http \
  -o jsonpath='{.spec.ingressClassName}')" != "nginx" ]]; then
  echo "FAIL: Ingress/kxed-http does not select IngressClass/nginx" >&2
  exit 1
fi

ingress_ready=false
for ((attempt = 1; attempt <= 90; attempt += 1)); do
  address="$(runtime_kube -n kxed get ingress kxed-http \
    -o jsonpath='{.status.loadBalancer.ingress[0].ip}{.status.loadBalancer.ingress[0].hostname}' \
    2>/dev/null || true)"
  if [[ -n "$address" ]]; then
    ingress_ready=true
    break
  fi
  sleep 2
done
if [[ "$ingress_ready" != "true" ]]; then
  runtime_kube -n kxed describe ingress kxed-http >&2
  echo "FAIL: ingress-nginx did not publish Ingress status" >&2
  exit 1
fi

service_node_port() {
  local namespace="$1"
  local service="$2"
  local port_name="$3"
  local service_type
  service_type="$(runtime_kube -n "$namespace" get service "$service" \
    -o jsonpath='{.spec.type}')"
  if [[ "$service_type" != "LoadBalancer" ]]; then
    echo "FAIL: Service/$service must remain type LoadBalancer" >&2
    return 1
  fi
  runtime_kube -n "$namespace" get service "$service" \
    -o "jsonpath={.spec.ports[?(@.name==\"$port_name\")].nodePort}"
}

node_address="$(runtime_kind_node_address)"
http_port="$(service_node_port ingress-nginx ingress-nginx-controller http)"
tcp_port="$(service_node_port kxed kxed-tcp business-tcp)"
udp_port="$(service_node_port kxed kxed-udp business-udp)"
for value in "$node_address" "$http_port" "$tcp_port" "$udp_port"; do
  if [[ -z "$value" ]]; then
    echo "FAIL: Ingress or L4 NodePort address is incomplete" >&2
    exit 1
  fi
done

if ! runtime_run_protocol_smoke "$node_address" "$http_port" "$tcp_port" "$udp_port"; then
  runtime_kube -n ingress-nginx logs deployment/ingress-nginx-controller \
    --tail=100 >&2 || true
  runtime_dump_fabric_diagnostics
  exit 1
fi
runtime_check_private_metrics
runtime_check_config_layer

echo "PASS: ingress-nginx carried HTTP and WebSocket, and L4 Services carried TCP and UDP"
