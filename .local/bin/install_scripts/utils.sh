#!/usr/bin/env bash
function print_and_run() {
  printf '+'
  printf ' %q' "$@"
  printf '\n'
  "$@"
}

function download_and_verify {
  local -r checksum_sha256="$1"
  shift 1
  local -r tmp_path="$(mktemp)"
  # shellcheck disable=SC2064
  trap "rm --force -- '${tmp_path}'" RETURN

  wget --no-verbose --no-show-progress --quiet --output-document=- "$@" > "${tmp_path}"

  if ! echo "${checksum_sha256} ${tmp_path}" | sha256sum --check --quiet; then
    echo "Wrong checksum for ${*}" 1>&2
    return 1
  fi
  cat "${tmp_path}"
}

function require_arch() {
  local -r expected="$1"
  local actual
  actual="$(dpkg --print-architecture 2> /dev/null || uname --machine)"
  if [[ ${actual} != "${expected}" ]]; then
    echo "Unsupported architecture: ${actual} (expected ${expected})" 1>&2
    return 1
  fi
}
