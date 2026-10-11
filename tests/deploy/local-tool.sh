#!/usr/bin/env bash
# 由 static.sh source。版本管理器的 shim 在未选版本时也能被 command -v 找到，只有实际运行成功才算本机可用，
# 否则按缺失处理，落到 KXED_DEPLOY_DOCKER 的容器分支。

local_tool() {
  case "$1" in
    caddy) caddy version ;;
    kubeconform) kubeconform -v ;;
    *) "$1" --version ;;
  esac >/dev/null 2>&1
}
