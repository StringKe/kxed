#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$repo_root"

context="${KXED_TEST_DEPLOY_SCHEMA_CONTEXT:-}"
if [[ "$context" != "kind-kxed-schema" ]]; then
  echo "FAIL: KXED_TEST_DEPLOY_SCHEMA_CONTEXT must be kind-kxed-schema" >&2
  exit 1
fi

kube() {
  kubectl --context "$context" "$@"
}

crds=(
  gatewayclasses.gateway.networking.k8s.io
  gateways.gateway.networking.k8s.io
  httproutes.gateway.networking.k8s.io
  tcproutes.gateway.networking.k8s.io
  udproutes.gateway.networking.k8s.io
)

for crd in "${crds[@]}"; do
  kube wait --for=condition=Established "crd/$crd" --timeout=120s
  served_versions="$(kube get "crd/$crd" -o jsonpath='{range .spec.versions[?(@.served==true)]}{.name}{"\n"}{end}')"
  if ! grep -qx v1 <<<"$served_versions"; then
    echo "FAIL: $crd does not serve gateway.networking.k8s.io/v1" >&2
    exit 1
  fi
done

kube wait --for=condition=Established crd/clienttrafficpolicies.gateway.envoyproxy.io --timeout=120s

kube get namespace kxed >/dev/null 2>&1 || kube create namespace kxed

for overlay in \
  deploy/k8s/gateway-api/app \
  deploy/k8s/gateway-api/split \
  deploy/k8s/rollback/gateway-api; do
  kube apply --server-side --dry-run=server -k "$overlay" >/dev/null
done

echo "PASS: Gateway API v1 resources pass Kubernetes server-side schema validation"
