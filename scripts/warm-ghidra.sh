#!/bin/sh
# Warm REA's Ghidra checkpoint for a binary, so later MCP tool calls load the
# analysed program in about a second instead of racing the host's 60-second
# deadline. The reasoning and the measurements are in docs/reversing-dkii-exe.md.
set -eu

usage() {
	printf 'usage: %s <binary> [checkpoint-dir]\n' "${0##*/}" >&2
	printf '  REA_BIN overrides the rea executable, the checkpoint dir defaults\n' >&2
	printf '  to $REA_GHIDRA_CHECKPOINT_DIR or /tmp/rea-ckpt\n' >&2
	exit 2
}

[ $# -ge 1 ] || usage
binary=$1
checkpoint_dir=${2:-${REA_GHIDRA_CHECKPOINT_DIR:-/tmp/rea-ckpt}}

[ -f "$binary" ] || {
	printf '%s: no such file\n' "$binary" >&2
	exit 1
}

rea=${REA_BIN:-}
if [ -z "$rea" ]; then
	rea=$(command -v rea 2>/dev/null || true)
fi
if [ -z "$rea" ]; then
	rea=$(find "$HOME/.npm/_npx" -path '*/node_modules/.bin/rea' -print 2>/dev/null | head -n 1)
fi
[ -n "$rea" ] || {
	printf 'rea not found; set REA_BIN to its path\n' >&2
	exit 1
}

REA_GHIDRA_CHECKPOINT_DIR=$checkpoint_dir
REA_GHIDRA_STARTUP_TIMEOUT_MS=${REA_GHIDRA_STARTUP_TIMEOUT_MS:-1800000}
export REA_GHIDRA_CHECKPOINT_DIR REA_GHIDRA_STARTUP_TIMEOUT_MS

printf 'warming %s in %s\n' "$binary" "$checkpoint_dir" >&2
started=$(date +%s)
"$rea" inspect "$binary" --json >/dev/null
printf 'ready in %ss\n' "$(( $(date +%s) - started ))" >&2
