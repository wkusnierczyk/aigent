#!/usr/bin/env bash
# Runs in the empty workspace of an eval run.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
cp "$here"/files/* .
