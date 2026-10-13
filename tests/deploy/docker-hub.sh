#!/usr/bin/env bash
# 由 static.sh、ec2-proxy-smoke.sh 与 deploy/compose/smoke.sh source：Docker Hub 镜像与仓库根 compose.yaml 一样按 KXED_SERVICES_REGISTRY 走镜像源。
# digest 不变，镜像源返回的是同一份内容；脚本里的 *_image 保持短名，static-manifests.sh 才能与部署清单逐字比对。

docker_hub_image() {
  local reference="$1"
  if [[ "${reference%%[:@]*}" != */* ]]; then
    reference="library/$reference"
  fi
  printf '%s/%s\n' "${KXED_SERVICES_REGISTRY:-docker.io}" "$reference"
}
