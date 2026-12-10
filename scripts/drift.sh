#!/usr/bin/env bash
# drift.sh — compare `aigent check` on a clone of anthropics/skills with the recorded snapshot.
#
# Usage:
#   scripts/drift.sh <aigent-binary> <clone-of-anthropics-skills> [fixtures-dir]
#
# Writes a Markdown report to stdout. Diagnostics go to stderr.
# Exit status:
#   0  no drift
#   1  drift (added, removed or changed skills, or changed licence files)
#   2  the comparison could not run (missing input, aigent crashed, empty or invalid output)
#
# The clone is untrusted data: nothing in it is executed, and every name taken from it is
# reduced to [A-Za-z0-9._-] before it reaches the report, so that the report can be pasted
# into an issue (no @mentions, no Markdown).
#
# Skills listed under "excluded" in expected.json are ignored. `aigent check` exits 1 when a
# skill has errors; that is expected and tolerated. Any other status is a failure.

set -euo pipefail

die() {
  echo "drift.sh: $*" >&2
  exit 2
}

[ $# -ge 2 ] && [ $# -le 3 ] || die "usage: drift.sh <aigent-binary> <clone> [fixtures-dir]"
aigent=$1
clone=$2
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
fixtures=${3:-$here/../tests/fixtures/anthropics-skills}

command -v jq > /dev/null || die "jq is required"
[ -x "$aigent" ] || die "not an executable: $aigent"
[ -d "$clone" ] || die "not a directory: $clone"
[ -f "$fixtures/expected.json" ] || die "missing $fixtures/expected.json"
[ -f "$fixtures/PIN" ] || die "missing $fixtures/PIN"

if command -v sha256sum > /dev/null; then
  hash_file() { sha256sum "$1" | cut -d' ' -f1; }
else
  hash_file() { shasum -a 256 "$1" | cut -d' ' -f1; }
fi

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# Run the check. Status 0 (clean) and 1 (some skill has errors) are both normal.
rc=0
"$aigent" check --recursive --format json "$clone" > "$tmp/check.json" 2> "$tmp/check.err" || rc=$?
if [ "$rc" -gt 1 ]; then
  head -c 2000 "$tmp/check.err" >&2
  die "aigent check failed with status $rc"
fi
jq -e 'type == "array" and length > 0' "$tmp/check.json" > /dev/null 2>&1 \
  || die "aigent check produced no usable JSON output (status $rc)"

# name -> sorted codes (the comparison known to match a full clone).
jq -S 'map({key: (.path | split("/") | last), value: ([.diagnostics[].code] | sort)}) | from_entries' \
  "$tmp/check.json" > "$tmp/upstream.json" || die "cannot read aigent output"

# name -> sha256 of LICENSE.txt, for the upstream skills and for the snapshot.
licences() { # <dir-of-skill> ... on stdin as NUL-separated "name\0dir\0" pairs
  while IFS= read -r -d '' name && IFS= read -r -d '' dir; do
    if [ -f "$dir/LICENSE.txt" ] && [ ! -L "$dir/LICENSE.txt" ]; then
      jq -cn --arg k "$name" --arg v "$(hash_file "$dir/LICENSE.txt")" '{($k): $v}'
    fi
  done | jq -s 'add // {}'
}
jq -j '.[] | ((.path | split("/") | last), "\u0000", .path, "\u0000")' "$tmp/check.json" \
  | licences > "$tmp/upstream-lic.json"
jq -j '.skills | keys[] | ., "\u0000"' "$fixtures/expected.json" \
  | while IFS= read -r -d '' name; do printf '%s\0%s\0' "$name" "$fixtures/$name"; done \
  | licences > "$tmp/snapshot-lic.json"

pinned=$(grep -oE '[0-9a-f]{40}' "$fixtures/PIN" | head -n 1 || true)
upstream_commit=$(git -C "$clone" rev-parse HEAD 2> /dev/null || true)

jq -rn \
  --slurpfile exp "$fixtures/expected.json" \
  --slurpfile up "$tmp/upstream.json" \
  --slurpfile ulic "$tmp/upstream-lic.json" \
  --slurpfile slic "$tmp/snapshot-lic.json" \
  --arg pinned "${pinned:-unknown}" \
  --arg commit "${upstream_commit:-unknown}" '
  def clean: gsub("[^A-Za-z0-9._-]"; "?") | .[0:64];
  def name: "`" + clean + "`";
  def codes: if length == 0 then "none" else map(clean) | join(", ") end;
  # Codes in $left that are not matched one to one by codes in $right.
  def unmatched($left; $right):
    reduce $right[] as $code ($left; index($code) as $i | if $i == null then . else del(.[$i]) end);
  def sha: if test("^[0-9a-f]{40}$") then .[0:12] else "unknown" end;

  ($exp[0].excluded // {} | keys) as $excluded
  | ($exp[0].skills) as $snap
  | ($up[0] | with_entries(select(.key as $k | $excluded | index($k) | not))) as $now
  | ($now | keys) as $nowk
  | ($snap | keys) as $snapk
  | ($nowk - $snapk) as $added
  | ($snapk - $nowk) as $removed
  | [ $nowk[] | select(. as $k | $snap[$k] != null and $snap[$k] != $now[$k]) ] as $changed
  | ($ulic[0]) as $ul | ($slic[0]) as $sl
  | [ ($snapk + $excluded)[] | select(. as $k | ($nowk + $excluded | index($k)) != null)
      | . as $k
      | select(($ul[$k] // null) != ($sl[$k] // null))
      | {name: $k,
         what: (if $sl[$k] == null then "licence file added"
                elif $ul[$k] == null then "licence file removed"
                else "licence file changed" end)} ] as $lic
  | (($added | length) + ($removed | length) + ($changed | length) + ($lic | length)) as $n
  | "# anthropics/skills drift report\n",
    "- Upstream commit: `\($commit | sha)`",
    "- Pinned snapshot: `\($pinned | sha)`" + (if $commit == $pinned then " (same commit)" else " (upstream has moved)" end),
    "- Skills compared: \($nowk | length) upstream, \($snapk | length) in the snapshot, \($excluded | length) excluded",
    "- Result: " + (if $n == 0 then "**no drift**" else "**drift** (\($n) difference" + (if $n == 1 then "" else "s" end) + ")" end),
    "",
    (if ($added | length) > 0 then
       "## Added skills\n", ($added[] | "- + \(name): \($now[.] | codes)"), "" else empty end),
    (if ($removed | length) > 0 then
       "## Removed skills\n", ($removed[] | "- - \(name): was \($snap[.] | codes)"), "" else empty end),
    (if ($changed | length) > 0 then
       "## Changed diagnostics\n",
       ($changed[] as $k
        | ([unmatched($now[$k]; $snap[$k])[] | "+" + clean]
           + [unmatched($snap[$k]; $now[$k])[] | "-" + clean]) as $d
        | "- \($k | name): \($d | join(" "))"),
       "" else empty end),
    (if ($lic | length) > 0 then
       "## Licence files\n", ($lic[] | "- \(.name | name): \(.what)"), "" else empty end),
    (if $n == 0 and $commit != $pinned then
       "The upstream commit differs from the pin, but no skill differs from the snapshot.\n" else empty end)
' > "$tmp/report.md" || die "cannot build the report"

cat "$tmp/report.md"
grep -q '^- Result: \*\*drift\*\*' "$tmp/report.md" && exit 1
exit 0
