#!/usr/bin/env bash
set -euo pipefail
umask 077

cd "$(git rev-parse --show-toplevel)"
if [[ $# != 1 ]]; then
    printf 'Usage: bash .codex/run-cursor.sh .codex/work/<spec>.md\n' >&2
    exit 64
fi

spec=$(realpath -e -- "$1")
if [[ "$spec" != "$PWD/.codex/work/"*.md || ! -f "$spec" || ! -s "$spec" ]]; then
    printf 'Expected a nonempty Markdown specification under .codex/work/.\n' >&2
    exit 64
fi

mkdir -p .codex/work/logs
exec 9>.codex/work/cursor.lock
if ! flock -n 9; then
    printf 'A Cursor execution is already active in this checkout.\n' >&2
    exit 75
fi
run=$(mktemp -d .codex/work/logs/cursor.XXXXXX)
printf 'Cursor evidence directory: %s\n' "$run"
model=grok-4.7-xhigh

for program in agent jq; do
    if ! command -v "$program" >/dev/null; then
        printf 'Infrastructure failure: %s is missing.\n' "$program" >&2
        exit 69
    fi
done

catalog_status=0
agent models </dev/null >"$run/models.out" 2>"$run/models.err" || catalog_status=$?
printf '%s\n' "$catalog_status" >"$run/models.exit"
if (( catalog_status != 0 )) ||
    ! awk -v model="$model" '$1 == model { found = 1 } END { exit !found }' "$run/models.out"; then
    printf 'Infrastructure failure: could not verify %s in the account catalog. See %s/models.*\n' "$model" "$run" >&2
    exit 69
fi

git rev-parse HEAD >"$run/head.before"
git status --porcelain=v1 --untracked-files=all >"$run/status.before"
git diff --stat >"$run/unstaged.before"
git diff --cached --stat >"$run/staged.before"

workflow_hash() {
    {
        printf '%s\0' AGENTS.md .gitignore
        find .codex -path .codex/work -prune -o -type f -print0
        find .cursor -type f -print0
    } | sort -z | xargs -0 sha256sum
}
workflow_hash >"$run/workflow.before"

prompt=$(cat <<'PROMPT'
You are Offish's Cursor Executor. Read the root AGENTS.md and applicable repository guidance. Follow the specification below. Apply any referenced original specification when handling a correction. Use only the assigned paths and scope. Never delegate or edit workflow controls. Run the specified validation commands, retaining actual command output and exit codes in tool events. Provide a concise final report listing modified files, implementation summary, commands and exit codes, test results, open issues, deviations and assumptions. Avoid printing secrets and sensitive configuration.
PROMPT
)
agent_status=0
agent -p --force --sandbox enabled --model "$model" --output-format stream-json \
    "$prompt"$'\n\n'"$(cat -- "$spec")" </dev/null >"$run/events.jsonl" 2>"$run/stderr.log" ||
    agent_status=$?
printf '%s\n' "$agent_status" >"$run/agent.exit"

workflow_hash >"$run/workflow.after"
if ! cmp -s "$run/workflow.before" "$run/workflow.after"; then
    printf 'Workflow controls changed during execution. Stop and review %s.\n' "$run" >&2
    exit 65
fi

if (( agent_status != 0 )); then
    printf 'Cursor exited %s. Inspect %s before classifying the failure.\n' "$agent_status" "$run" >&2
    exit "$agent_status"
fi

jq -er 'select(.type == "system" and .subtype == "init") | .model | strings | select(length > 0)' \
    "$run/events.jsonl" >"$run/model.txt"
# Cursor's catalog omits the context size that its initialization label shows.
if ! grep -Eq '^Grok 4\.7( [0-9]+K)? +Extra High$' "$run/model.txt"; then
    printf 'Could not verify the effective Cursor model. See %s/model.txt.\n' "$run" >&2
    exit 69
fi
jq -er 'select(.type == "result" and .subtype == "success" and .is_error == false) | .result | strings | select(length > 0)' \
    "$run/events.jsonl" >"$run/report.md"
printf 'Cursor reported model: %s\nReport: %s/report.md\n' "$(cat "$run/model.txt")" "$run"
