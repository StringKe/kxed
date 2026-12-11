#!/usr/bin/env bash
set -euo pipefail

has_failure=0
for r in "${RES_B1:-}" "${RES_B2:-}" "${RES_B3:-}" "${RES_B4:-}" "${RES_REL:-}"; do
  if [[ "${r}" == "failure" || "${r}" == "cancelled" ]]; then
    has_failure=1
  fi
done

all_done="false"
if [[ "${ALL_B1:-}" == "true" || "${ALL_B2:-}" == "true" || "${ALL_B3:-}" == "true" || "${ALL_B4:-}" == "true" ]]; then
  all_done="true"
fi

last_remaining="${REM_B4:-${REM_B3:-${REM_B2:-${REM_B1:-unknown}}}}"
last_retry="${RETRY_B4:-${RETRY_B3:-${RETRY_B2:-${RETRY_B1:-}}}}"

if [[ "${has_failure}" -ne 0 || "${RES_B1:-}" != "success" ]]; then
  status="失败/已取消"
elif [[ "${DRY_RUN:-false}" == "true" ]]; then
  status="预演完成 (dry-run)"
elif [[ "${all_done}" == "true" && "${RES_REL:-}" == "success" ]]; then
  status="全部发布"
else
  status="待续"
fi

if [[ -n "${GITHUB_STEP_SUMMARY:-}" ]]; then
  {
    echo "## Publish Summary: ${status}"
    echo ""
    echo "- Tag: \`${RELEASE_TAG:-unknown}\`"
    echo "- Verified SHA: \`${COMMIT_SHA:-unknown}\`"
    echo "- Trusted CI: \`${VERIFIED_CI_WORKFLOW:-none}\` (run \`${VERIFIED_CI_RUN_ID:-none}\`)"
    echo "- Batches: B1=\`${RES_B1:-}\`, B2=\`${RES_B2:-}\`, B3=\`${RES_B3:-}\`, B4=\`${RES_B4:-}\`, Release=\`${RES_REL:-}\`"
    if [[ "${status}" == "待续" ]]; then
      echo "- Remaining crates: \`${last_remaining}\`"
      echo "- Next retry after: \`${last_retry:-manual resume via workflow_dispatch}\`"
    fi
  } >> "${GITHUB_STEP_SUMMARY}"
fi

echo "Publish Summary: ${status} (tag=${RELEASE_TAG:-unknown}, sha=${COMMIT_SHA:-unknown})"
if [[ "${status}" == "失败/已取消" ]]; then
  echo "::error::Publish workflow failed or was cancelled." >&2
  exit 1
fi
