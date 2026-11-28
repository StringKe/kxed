#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=tests/deploy/k8s-runtime-common.sh
source "$script_dir/k8s-runtime-common.sh"

runtime_require_environment
runtime_wait_app_endpoints
