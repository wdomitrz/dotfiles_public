#!/usr/bin/env bash
source "${HOME}"/.local/bin/install_scripts/utils.sh

function install_deb_from_url() {
  package_file="$(mktemp /tmp/XXXXXX.deb)"
  download_and_verify "$@" > "${package_file}"
  sudo DEBIAN_FRONTEND=noninteractive \
    apt-get install --yes --quiet=2 "${package_file}"
  rm --force "${package_file}"
}

function enable_source_and_list_packages() {
  set -euo pipefail
  sources_file=/etc/apt/sources.list.d/"$1"

  if grep --quiet '^Enabled: yes$' "${sources_file}"; then
    return 0
  fi
  if grep --quiet '^Signed-By:$' "${sources_file}"; then
    echo 1>&2 "${sources_file} already has Signed-By section. Invalid format."
    return 1
  fi

  key_source=$(grep 'key_source: ' "${sources_file}" | sed 's/key_source: //g')
  key_sha256=$(grep 'key_sha256: ' "${sources_file}" | sed 's/key_sha256: //g')
  signed_by=$(
    echo "Signed-By:"
    download_and_verify "${key_sha256}" "${key_source}" \
      | sed --expression='s|^$|.|g' --expression='s|^| |g'
  )
  printf '%s\n' "${signed_by}" | sudo sponge -a "${sources_file}"

  sudo sed --in-place 's/^Enabled: no$/Enabled: yes/g' "${sources_file}"

  (grep '^packages_to_install: ' "${sources_file}" || true) \
    | sed 's/packages_to_install: //g'
}

function enable_sources_and_install_packages() {
  packages_to_install=""
  while [[ $# -gt 0 ]]; do
    packages_from_this_source="$(enable_source_and_list_packages "$1")"
    packages_to_install="${packages_to_install} ${packages_from_this_source}"
    shift 1
  done
  read -r -a packages_to_install <<< "${packages_to_install}"

  sudo DEBIAN_FRONTEND=noninteractive apt-get update --yes --quiet=2 \
    && sudo DEBIAN_FRONTEND=noninteractive \
      apt-get install --yes --quiet=2 "${packages_to_install[@]}"
}

function install_packages_external() {
  enable_sources_and_install_packages \
    google_chrome.sources \
    nordvpn.sources \
    signal.sources \
    tailscale.sources \
    vscode.sources
}

function not_sudo() {
  "$@"
}

function install_to_given_location() {
  local -r save_dir="$1" \
    link_dir="$2" \
    sudo_or_not_sudo="$3" \
    url="$4" \
    checksum_sha256="$5" \
    relative_binary_path="$6" \
    decompression_option="$7"

  "${sudo_or_not_sudo}" mkdir --parents "${save_dir}" "${link_dir}"

  download_and_verify "${checksum_sha256}" "${url}" \
    | "${sudo_or_not_sudo}" tar --extract \
      "${decompression_option}" \
      --directory="${save_dir}"

  "${sudo_or_not_sudo}" ln --symbolic --relative --force "${save_dir}"/"${relative_binary_path}" "${link_dir}"/
}

function no_graphical_target() {
  sudo systemctl set-default multi-user.target
}

function install_nvim() {
  require_arch amd64
  # appimage url: https://github.com/neovim/neovim/releases/download/stable/nvim.appimage
  [[ $# -ne 3 ]] && exit 1
  local -r save_dir="$1" link_dir="$2" sudo_or_not_sudo="$3"
  install_to_given_location "${save_dir}" "${link_dir}" "${sudo_or_not_sudo}" \
    'https://github.com/neovim/neovim/releases/download/v0.12.2/nvim-linux-x86_64.tar.gz' \
    '31cf85945cb600d96cdf69f88bc68bec814acbff50863c5546adef3a1bcef260' \
    nvim-linux-x86_64/bin/nvim \
    --ungzip
}

function install_system_nvim() {
  install_nvim /opt /usr/bin sudo
}

function install_global_main() {
  set -euo pipefail
  shopt -s inherit_errexit || true
  source "${HOME}"/.local/bin/install_scripts/install_packages.sh --source-only

  print_and_run install_packages_external
  print_and_run install_system_nvim
  print_and_run update_and_upgrade
}

if [[ $# -ne 1 ]] || [[ ${1} != "--source-only" ]]; then
  install_global_main "${@}"
fi
