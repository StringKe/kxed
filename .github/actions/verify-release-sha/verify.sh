#!/usr/bin/env bash
set -euo pipefail

MODE="${MODE:-}"
GH_REPO="${GH_REPO:-}"
RELEASE_TAG="${RELEASE_TAG:-}"
EXPECTED_SHA="${EXPECTED_SHA:-}"
CHECK_HEAD="${CHECK_HEAD:-false}"
TRUSTED_WORKFLOWS="${TRUSTED_WORKFLOWS:-ci.yml=Verify Workspace & Packaging,ci-fast.yml=CI Fast Summary}"

die() {
  echo "::error::$*" >&2
  exit 1
}

[[ -n "${MODE}" ]] || die "MODE must be set to 'verify-ci' or 'verify-tag'."
[[ -n "${GH_REPO}" ]] || die "GH_REPO must be set."
[[ -n "${RELEASE_TAG}" ]] || die "RELEASE_TAG must be set."

resolve_tag_commit_sha() {
  local tag="$1"
  local ref_json obj_type obj_sha hops=0

  ref_json="$(gh api "repos/${GH_REPO}/git/ref/tags/${tag}" 2>/dev/null)" \
    || die "Failed to resolve tag '${tag}' via GitHub API on '${GH_REPO}'."

  obj_type="$(jq -r '.object.type // empty' <<<"${ref_json}")"
  obj_sha="$(jq -r '.object.sha // empty' <<<"${ref_json}")"

  while [[ "${obj_type}" == "tag" ]]; do
    hops=$((hops + 1))
    if [[ "${hops}" -gt 5 ]]; then
      die "Tag '${tag}' exceeded maximum annotated tag dereference depth."
    fi
    local tag_json
    tag_json="$(gh api "repos/${GH_REPO}/git/tags/${obj_sha}" 2>/dev/null)" \
      || die "Failed to dereference annotated tag object '${obj_sha}' for '${tag}'."
    obj_type="$(jq -r '.object.type // empty' <<<"${tag_json}")"
    obj_sha="$(jq -r '.object.sha // empty' <<<"${tag_json}")"
  done

  if [[ "${obj_type}" != "commit" ]]; then
    die "Tag '${tag}' resolved to object type '${obj_type}' instead of 'commit'."
  fi
  if [[ ! "${obj_sha}" =~ ^[0-9a-f]{40}$ ]]; then
    die "Tag '${tag}' resolved to invalid commit SHA '${obj_sha}'."
  fi

  printf '%s\n' "${obj_sha}"
}

verify_local_head() {
  local expected="$1"
  local actual
  actual="$(git rev-parse HEAD)" \
    || die "Failed to read local git HEAD."
  if [[ "${actual}" != "${expected}" ]]; then
    die "Local checkout HEAD '${actual}' does not match verified commit SHA '${expected}' for tag '${RELEASE_TAG}'."
  fi
}

verify_trusted_ci() {
  local target_sha="$1"
  local verified_workflow=""
  local verified_run_id=""
  local verified_job_name=""
  local diagnostics=()

  IFS=',' read -r -a pairs <<<"${TRUSTED_WORKFLOWS}"
  for pair in "${pairs[@]}"; do
    local wf_file="${pair%%=*}"
    local summary_job="${pair#*=}"
    [[ -n "${wf_file}" && -n "${summary_job}" ]] || die "Invalid TRUSTED_WORKFLOWS entry '${pair}'."

    local runs_json
    if ! runs_json="$(gh api "repos/${GH_REPO}/actions/workflows/${wf_file}/runs?head_sha=${target_sha}&per_page=100" 2>/dev/null)"; then
      diagnostics+=("${wf_file}: API query failed or workflow not found")
      continue
    fi

    local matching_run_ids
    matching_run_ids="$(jq -r --arg sha "${target_sha}" '
      (.workflow_runs // [])
      | map(select(
          .head_sha == $sha
          and .status == "completed"
          and .conclusion == "success"
          and (.event == "push" or .event == "pull_request" or .event == "workflow_dispatch" or .event == "merge_group")
        ))
      | sort_by(.run_number // .id)
      | reverse
      | .[].id
    ' <<<"${runs_json}")"

    if [[ -z "${matching_run_ids}" ]]; then
      local seen_states
      seen_states="$(jq -r --arg sha "${target_sha}" '
        (.workflow_runs // [])
        | map(select(.head_sha == $sha) | "\(.id):\(.status)/\(.conclusion // "null")")
        | if length == 0 then "no runs for SHA" else join(", ") end
      ' <<<"${runs_json}")"
      diagnostics+=("${wf_file}: no successful completed run (${seen_states})")
      continue
    fi

    while IFS= read -r run_id; do
      [[ -n "${run_id}" ]] || continue
      local jobs_json
      if ! jobs_json="$(gh api "repos/${GH_REPO}/actions/runs/${run_id}/jobs?per_page=100" 2>/dev/null)"; then
        diagnostics+=("${wf_file}#${run_id}: failed to fetch jobs")
        continue
      fi

      local job_verdict
      job_verdict="$(jq -r --arg sha "${target_sha}" --arg summary_job "${summary_job}" '
        (.jobs // []) as $jobs
        | ($jobs | map(select(.name == $summary_job))) as $summary_matches
        | ($jobs | map(select(.conclusion == "failure" or .conclusion == "cancelled" or .conclusion == "timed_out"))) as $bad_jobs
        | if ($summary_matches | length) == 0 then
            "missing_summary"
          elif ($summary_matches | any(.head_sha != null and .head_sha != $sha)) then
            "sha_mismatch"
          elif ($bad_jobs | length) > 0 then
            "has_failed_or_cancelled_job"
          elif ($summary_matches | any(.status == "completed" and .conclusion == "success")) then
            "ok"
          else
            "summary_not_success:" + ($summary_matches | map("\(.status)/\(.conclusion // "null")") | join(","))
          end
      ' <<<"${jobs_json}")"

      if [[ "${job_verdict}" == "ok" ]]; then
        verified_workflow="${wf_file}"
        verified_run_id="${run_id}"
        verified_job_name="${summary_job}"
        break 2
      else
        diagnostics+=("${wf_file}#${run_id}: ${job_verdict}")
      fi
    done <<<"${matching_run_ids}"
  done

  if [[ -z "${verified_run_id}" ]]; then
    local joined
    joined="$(IFS='; '; echo "${diagnostics[*]}")"
    die "Refusing publish: tag '${RELEASE_TAG}' (SHA ${target_sha}) has no verified successful summary check on trusted CI workflows (${TRUSTED_WORKFLOWS}). Details: ${joined}"
  fi

  echo "Verified trusted CI: workflow=${verified_workflow}, run_id=${verified_run_id}, summary_job='${verified_job_name}', sha=${target_sha}"
  if [[ -n "${GITHUB_OUTPUT:-}" ]]; then
    {
      echo "commit_sha=${target_sha}"
      echo "verified_ci_workflow=${verified_workflow}"
      echo "verified_ci_run_id=${verified_run_id}"
      echo "verified_ci_job=${verified_job_name}"
    } >> "${GITHUB_OUTPUT}"
  fi
}

COMMIT_SHA="$(resolve_tag_commit_sha "${RELEASE_TAG}")"
echo "Resolved tag '${RELEASE_TAG}' -> ${COMMIT_SHA}"

if [[ -n "${EXPECTED_SHA}" ]]; then
  if [[ ! "${EXPECTED_SHA}" =~ ^[0-9a-f]{40}$ ]]; then
    die "Invalid EXPECTED_SHA '${EXPECTED_SHA}'."
  fi
  if [[ "${COMMIT_SHA}" != "${EXPECTED_SHA}" ]]; then
    die "Tag '${RELEASE_TAG}' moved or mismatched: expected SHA '${EXPECTED_SHA}', but remote tag currently resolves to '${COMMIT_SHA}'."
  fi
fi

if [[ "${CHECK_HEAD}" == "true" ]]; then
  verify_local_head "${COMMIT_SHA}"
fi

case "${MODE}" in
  verify-ci)
    verify_trusted_ci "${COMMIT_SHA}"
    ;;
  verify-tag)
    [[ -n "${EXPECTED_SHA}" ]] || die "EXPECTED_SHA is required when MODE=verify-tag."
    echo "Confirmed tag '${RELEASE_TAG}' still points to verified SHA ${COMMIT_SHA}."
    if [[ -n "${GITHUB_OUTPUT:-}" ]]; then
      echo "commit_sha=${COMMIT_SHA}" >> "${GITHUB_OUTPUT}"
    fi
    ;;
  *)
    die "Unsupported MODE '${MODE}'. Expected 'verify-ci' or 'verify-tag'."
    ;;
esac
