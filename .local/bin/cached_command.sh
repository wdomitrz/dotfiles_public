#!/usr/bin/env bash
set -euo pipefail

function usage_and_exit() {
  echo "usage: $(basename "$0") [-h|--help] [--overwrite] <command> [<command_params>]"
  exit "$1"
}

if [[ $# -eq 0 ]]; then
  usage_and_exit 1
fi

overwrite=false
case "$1" in
  -h | --help)
    usage_and_exit 0
    ;;
  --overwrite)
    overwrite=true
    shift 1
    ;;
  *) ;;
esac

base_cache_dir="${XDG_CACHE_HOME:-${HOME}/.cache}/cached_command"

args_hash="$(printf '%s\t\0' "${PWD}" "$@" | md5sum | awk '{print $1}')"
cache_file="${base_cache_dir}/${args_hash}.txt"

if "${overwrite}" || [[ ! -f ${cache_file} ]]; then
  # shellcheck disable=SC2174
  mkdir --parents --mode=700 "$(dirname "${cache_file}")"

  tmp_file="$(mktemp "${cache_file}.XXXXXX")"
  # shellcheck disable=SC2064
  trap 'rm --force -- "${tmp_file}"' EXIT
  "$@" > "${tmp_file}"
  chmod u=rw,g=,o= "${tmp_file}"
  mv --force -- "${tmp_file}" "${cache_file}"
fi
cat "${cache_file}"
