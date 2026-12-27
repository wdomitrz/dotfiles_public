#!/usr/bin/env sh
paste_clipboard \
  | exec qr.rs --quiet-zone 1 "$@"
