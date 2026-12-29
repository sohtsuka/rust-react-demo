#!/usr/bin/env bash
# Code scanning が無効な場合のみ、SARIF の送信先を Actions の成果物に切り替える。
set -euo pipefail

response=$(mktemp)
trap 'rm -f "$response"' EXIT
status=$(curl -sS -o "$response" -w '%{http_code}' \
  -H "Authorization: Bearer $GH_TOKEN" \
  "$GITHUB_API_URL/repos/$GITHUB_REPOSITORY/code-scanning/analyses?per_page=1")
if [[ $status == 200 ]]; then
  echo 'upload=always' >> "$GITHUB_OUTPUT"
elif [[ $status == 403 ]] && jq -e '.message | startswith("Code scanning is not enabled")' "$response" >/dev/null; then
  echo '::warning::Code scanning is disabled. Review the SARIF artifact in this run.'
  echo 'upload=never' >> "$GITHUB_OUTPUT"
else
  echo "::error::Unable to check Code scanning availability (HTTP $status)"
  exit 1
fi
