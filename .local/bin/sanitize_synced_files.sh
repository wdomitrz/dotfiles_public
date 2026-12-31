#!/usr/bin/env bash
function format_all_files() {
  git-ls | grep -v '.local/opt/' \
    | xargs --delimiter '\n' --no-run-if-empty format.rs
}

function lint_sources_files() {
  for f in $(git-ls | grep "\.sources$"); do
    if grep --quiet '^Enabled: no$' "${f}" \
      && grep --quiet '^Signed-By:' "${f}"; then
      echo "${f} is not enabled, but already signed" && return 1
    fi
    if ! grep --quiet '^Signed-By:' "${f}" \
      && ! grep --quiet '^key_source:' "${f}"; then
      echo "${f} is not signed, and doesn't have a key_source" && return 1
    fi
    if grep --quiet '^Enabled: yes$' "${f}" \
      && ! grep --quiet '^Signed-By:' "${f}"; then
      echo "${f} is enabled, but not signed" && return 1
    fi
  done
}

function lint_shell_files() {
  git_root="$(git rev-parse --show-toplevel)"
  (
    # Automatically apply fixes
    git-ls | grep "\.sh$" \
      | xargs --delimiter '\n' --no-run-if-empty readlink -f \
      | parallel shellcheck --exclude=SC1091,SC2312 --enable=all --format=diff \
      | sed "s|--- ${git_root}|--- a|g" \
      | sed "s|+++ ${git_root}|+++ b|g" \
      | patch --strip=1 --directory="${git_root}"
  ) || (
    # Show all errors
    git-ls | grep "\.sh$" \
      | parallel shellcheck --exclude=SC1091,SC2312 --enable=all
  )
}

function lint_python_files() {
  git-ls | grep "\.py$" \
    | xargs --delimiter '\n' --no-run-if-empty readlink -f \
    | grep -v -e ".local/opt/" \
    | xargs --delimiter '\n' --no-run-if-empty \
      ruff check --quiet --extend-select I --fix \
      --config "${HOME}"/.config/dotfiles/pyproject.toml
}

function type_python_files() {
  git-ls | grep "\.py$" | xargs readlink -f \
    | grep -v -e ".local/opt/" \
    | xargs --delimiter '\n' --no-run-if-empty \
      basedpyright \
      --pythonpath "$(command -v python3)" \
      --project "${HOME}"/.config/dotfiles/pyproject.toml \
    | not grep --invert-match "0 errors, 0 warnings, 0 notes"
}

function get_all_files_without_extensions() {
  for file in $(
    git-ls \
      | grep -v -e ".local/opt/"
  ); do
    [[ -L ${file} ]] && continue # Ignore links
    base_file_name="$(basename "${file}")"
    [[ ${base_file_name} == ?*.* ]] && continue    # Check if the file has an extension
    [[ ${base_file_name} == ".keep" ]] && continue # Check if the file is a keep file
    echo "${file}"
  done
}

function get_all_files_covered_by_extension_links() {
  git-ls \
    | (grep ".config/extension_links/" || true) \
    | xargs --delimiter '\n' --no-run-if-empty readlink -f \
    | xargs --delimiter '\n' --no-run-if-empty realpath -q \
    | sed "s|^$(pwd)/||g"
}

function cleanup_extension_links() {
  for file in $(git-ls \
    | grep ".config/extension_links/"); do
    if [[ ! -L ${file} ]]; then
      git rm --force "${file}"
      continue
    fi
    local target
    target="$(readlink -f "${file}")"
    if [[ ! -e ${target} ]] || [[ ! -f ${target} ]]; then
      git rm --force "${file}"
    fi
  done
}

function create_extension_links() {
  local git_root
  git_root="$(git rev-parse --show-toplevel)"
  local extension_links_dir=".config/extension_links"

  while IFS= read -r file; do
    [[ -z ${file} ]] && continue
    local link_path="${extension_links_dir}/${file}.unknown"
    local link_dir
    link_dir="$(dirname "${link_path}")"

    local depth
    depth="$(echo "${link_path}" | tr -cd '/' | wc -c)"
    local prefix=""
    for ((i = 0; i < depth; i++)); do
      prefix="../${prefix}"
    done

    mkdir -p "${git_root}/${link_dir}"

    echo "Creating extension link: ${link_path} -> ${prefix}${file}"
    ln -s -- "${prefix}${file}" "${git_root}/${link_path}"
    git add --force --intent-to-add "${link_path}"
  done < <(comm -23 <(
    get_all_files_without_extensions | sort
  ) <(
    get_all_files_covered_by_extension_links | sort
  ))
}

# Parallel execution with tracking processes ###################################
function run_and_save() {
  set -euo pipefail
  local name="$1"
  (
    "$@"
    echo -n "${name}"
    echo -e "\tdone"
  ) &
  step_pids+=("$!")
}

function gitignore_regenerate() {
  git_root="$(git rev-parse --show-toplevel)"
  (
    echo '*'
    git-ls | sed 's/^/!/g' | LC_ALL=C sort
  ) > "${git_root}"/.gitignore
}

function lint_unknown_extension_links() {
  local unknown_links
  unknown_links="$(git-ls | grep --extended-regexp '^\.config/extension_links/.*\.unknown$' || true)"
  if [[ -n ${unknown_links} ]]; then
    echo "Extension links with an unknown kind (git mv them to the right suffix):" >&2
    echo "${unknown_links}" >&2
    return 1
  fi
}

function sync_extension_links_and_gitignore() {
  cleanup_extension_links
  create_extension_links
  gitignore_regenerate
  lint_unknown_extension_links
}

all_stages=(
  sync_extension_links_and_gitignore
  lint_sources_files
  lint_python_files
  lint_shell_files
  format_all_files
  type_python_files
)

function resolve_stages() {
  local -a requested=("$@")
  if [[ ${#requested[@]} -eq 0 ]]; then
    requested=(all)
  fi
  selected_stages=()
  local stage
  for stage in "${requested[@]}"; do
    if [[ ${stage} == "all" ]]; then
      selected_stages+=("${all_stages[@]}")
      continue
    fi
    if [[ " ${all_stages[*]} " != *" ${stage} "* ]]; then
      echo "Unknown stage: ${stage}" >&2
      echo "Available stages: all ${all_stages[*]}" >&2
      return 1
    fi
    selected_stages+=("${stage}")
  done
}

function sanitize_synced_main() {
  local -a selected_stages
  resolve_stages "$@"
  source "${HOME}"/.profile
  cd "$(git rev-parse --show-toplevel)" || return 1

  local -a step_pids=()
  local stage
  for stage in "${selected_stages[@]}"; do
    run_and_save "${stage}"
  done
  local status=0
  local pid
  for pid in "${step_pids[@]}"; do
    wait "${pid}" || status=$?
  done
  return "${status}"
}

################################################################################

if [[ $# -ne 1 ]] || [[ ${1} != "--source-only" ]]; then
  set -euo pipefail

  LC_ALL=C sanitize_synced_main "${@}"
fi
