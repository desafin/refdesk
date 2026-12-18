#!/usr/bin/env bash
# Waits for the CI workflow (.github/workflows/ci.yml) of a commit pushed to main and fails unless
# it passed. The release workflow runs it instead of running the gates again: a release is tagged on
# a commit of main, and that commit's CI run is its gate (docs/RELEASING.md).
#
#   scripts/wait-for-ci.sh [COMMIT]      a commit or a tag (default: HEAD)
#
# Needs gh with a token that can read the repository's Actions (GH_TOKEN, or gh's own login). The
# repository is GITHUB_REPOSITORY, or the one gh finds from the checkout. In seconds:
# WAIT_FOR_CI_START how long a run may take to appear (default 600), WAIT_FOR_CI_TIMEOUT how long to
# wait in all (default 6600, under the 120 minutes of the release job), WAIT_FOR_CI_POLL between
# looks (default 30).
set -euo pipefail

cd "$(dirname "$0")/.."

sha="$(git rev-parse --verify "${1:-HEAD}^{commit}")"
repo="${GITHUB_REPOSITORY:-$(gh repo view --json nameWithOwner --jq .nameWithOwner)}"
start="${WAIT_FOR_CI_START:-600}"
timeout="${WAIT_FOR_CI_TIMEOUT:-6600}"
poll="${WAIT_FOR_CI_POLL:-30}"

fail() {
    if [ -n "${GITHUB_ACTIONS:-}" ]; then
        echo "::error::$1"
    else
        echo "wait-for-ci.sh: $1" >&2
    fi
    exit 1
}

# One line per run: status, conclusion ("-" while running), address.
runs() {
    gh api "repos/$repo/actions/workflows/ci.yml/runs?head_sha=$sha&event=push&branch=main&per_page=100" \
        --jq '.workflow_runs[] | [.status, (.conclusion // "-"), .html_url] | @tsv'
}

echo "CI of $sha on main ($repo)"
began=$SECONDS
while :; do
    waited=$((SECONDS - began))
    if list="$(runs)"; then
        if [ -n "$list" ]; then
            # A run that passed is enough; one that was re-run counts with its last attempt.
            passed="$(awk -F '\t' '$1 == "completed" && $2 == "success" { print $3; exit }' <<<"$list")"
            if [ -n "$passed" ]; then
                echo "passed: $passed"
                exit 0
            fi
            if ! awk -F '\t' '$1 != "completed" { found = 1 } END { exit !found }' <<<"$list"; then
                last="$(head -n 1 <<<"$list")"
                fail "CI of $sha ended '$(cut -f 2 <<<"$last")': $(cut -f 3 <<<"$last"). Re-run its failed jobs; once it passes, re-run the failed jobs of this release."
            fi
            echo "running (${waited}s): $(awk -F '\t' '$1 != "completed" { print $3; exit }' <<<"$list")"
        elif [ "$waited" -ge "$start" ]; then
            fail "no CI run of $sha pushed to main after ${start}s. A release is tagged on a commit of main (docs/RELEASING.md): move the tag there."
        else
            echo "no CI run yet (${waited}s)"
        fi
    else
        echo "GitHub did not answer (${waited}s); asking again"
    fi
    if [ "$waited" -ge "$timeout" ]; then
        fail "CI of $sha has not finished after ${timeout}s. Once it passes, re-run the failed jobs of this release."
    fi
    sleep "$poll"
done
