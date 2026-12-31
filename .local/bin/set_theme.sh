#!/usr/bin/env bash
set +e
set -uo pipefail

function help_and_exit() {
  echo "usage:$0 [dark/light/toggle]"
  exit 1
}

function set_gtk4_theme() {
  dark_or_light="$1"
  if [[ ${dark_or_light} == "dark" ]]; then
    theme_name="Adwaita-dark"
  else
    theme_name="Adwaita"
  fi

  if ! command -v gsettings > /dev/null; then
    return
  fi

  gsettings set org.gnome.desktop.interface gtk-theme "${theme_name}"
  gsettings set org.gnome.desktop.interface color-scheme prefer-"${dark_or_light}"
}

function set_theme_though_links() {
  local -r theme_path="$1"
  local -r dark_or_light="$2"

  local -r theme_dir="$(dirname "${theme_path}")"
  local -r theme_filename="$(basename "${theme_path}")"
  local -r extension="${theme_filename##*.}"
  local -r base_filename="${theme_filename%.*}"

  local -r styled_theme_path="${theme_dir}"/"${base_filename}"_"${dark_or_light}"."${extension}"

  mkdir --parents "${theme_dir}"
  rm --force "${theme_path}"
  ln --symbolic --relative --force "${styled_theme_path}" "${theme_path}"
}

function set_alacritty_theme() {
  local -r theme_path="${HOME}"/.config/alacritty/theme.toml
  set_theme_though_links "${theme_path}" "$@"
  touch "${theme_path}"
}

function set_background_theme() {
  local -r theme_path="${HOME}"/.local/share/backgrounds/backgrounds.dir
  set_theme_though_links "${theme_path}" "$@"
  set_background.sh
}

function set_bat_theme() {
  local -r theme_path="${HOME}"/.config/bat/config
  set_theme_though_links "${theme_path}" "$@"
}

function set_nvim_theme() {
  local -r theme_path="${HOME}"/.config/nvim/theme.txt
  local -r dark_or_light="$1"
  echo "${dark_or_light}" > "${theme_path}"
}

function set_rofi_theme() {
  local -r theme_path="${HOME}"/.config/rofi/theme.rasi
  set_theme_though_links "${theme_path}" "$@"
}

function set_gtk3_theme() {
  local -r theme_path="${HOME}"/.config/gtk-3.0/settings.ini
  set_theme_though_links "${theme_path}" "$@"
}

function set_local_theme() {
  local -r theme_path="${HOME}"/.config/theme/theme.txt
  set_theme_though_links "${theme_path}" "$@"
}

function set_theme_local() {
  dark_or_light="$1"

  set_local_theme "${dark_or_light}" &
  set_gtk3_theme "${dark_or_light}" &
  set_gtk4_theme "${dark_or_light}" &
  set_alacritty_theme "${dark_or_light}" &
  set_background_theme "${dark_or_light}" &
  set_bat_theme "${dark_or_light}" &
  set_nvim_theme "${dark_or_light}" &
  set_rofi_theme "${dark_or_light}" &
  wait
}

function set_theme() {
  while IFS= read -r ssh_host; do
    ssh -n -o BatchMode=yes -o ConnectTimeout=5 "${ssh_host}" -- "$(typeset -f); set_theme_local" "$@" &
  done < <(
    cat "${HOME}"/.config/set_theme/ssh_hosts.sorted.txt 2> /dev/null || true
  )

  set_theme_local "$@"
}

function get_theme() {
  local -r theme_file="${HOME}"/.config/theme/theme.txt
  [[ -f ${theme_file} ]] && cat "${theme_file}" || echo light
}

function toggle_theme() {
  theme="$(get_theme)"
  if [[ ${theme} == "dark" ]]; then
    set_theme "light"
  else
    set_theme "dark"
  fi
}

function main() {
  if [[ $# -ne 1 ]]; then
    help_and_exit
  fi
  theme="$1"
  case "${theme}" in
    light)
      set_theme "light"
      ;;
    dark)
      set_theme "dark"
      ;;
    toggle)
      toggle_theme
      ;;
    *)
      help_and_exit
      ;;
  esac

}

if [[ $# -ne 1 ]] || [[ ${1} != "--source-only" ]]; then
  main "${@}"
fi
