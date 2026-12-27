#!/usr/bin/env sh
set -eu
"${HOME}/.local/bin/sanitize_synced_files.sh"
git diff --no-ext-diff --exit-code
