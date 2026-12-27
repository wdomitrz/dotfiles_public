#!/usr/bin/env bash
source "${HOME}"/.local/bin/install_scripts/utils.sh

function copy_global_configs() {
  check_integrity_of_tracked_dir.sh "${HOME}"/.config/etc \
    && sudo cp --update --backup=numbered --recursive \
      "${HOME}"/.config/etc/. /etc/
}

function regenerate_grub_post_config_copy() {
  sudo update-initramfs -u > /dev/null
  sudo update-grub 2> /dev/null
}

function reconfigure_tlp_post_config_copy() {
  sudo systemctl restart tlp
}

function add_user_to_groups() {
  for group in sudo audio video users netdev bluetooth lpadmin nordvpn kvm input uinput libvirt; do
    sudo groupadd --force "${group}"
    sudo usermod --append --groups "${group}" "${USER}" \
      || echo "Adding to ${group} failed"
  done
}

function enable_32_bit_architecture() {
  sudo dpkg --add-architecture i386
}

function update_locales() {
  sudo dpkg-reconfigure --frontend noninteractive locales 2> /dev/null
}

function enable_unattended_upgrades() {
  sudo systemctl daemon-reload
  sudo systemctl enable --now unattended-upgrades --quiet
  sudo systemctl enable --now apt-daily.timer apt-daily-upgrade.timer
}

function create_swap_file() {
  local -r swapfile_location="/home/swapfile"
  local -r swapfile_fstab_entry="${swapfile_location} none swap sw 0 0"

  if ! [[ -f ${swapfile_location} ]]; then
    sudo fallocate -l 2G "${swapfile_location}"
    sudo chmod 600 "${swapfile_location}"
    sudo mkswap "${swapfile_location}"
  fi

  if ! grep --quiet --fixed-strings --line-regexp "${swapfile_location}" \
    <<< "$(swapon --show=NAME --noheadings)"; then
    sudo swapon "${swapfile_location}"
  fi

  if ! grep --quiet --fixed-strings "${swapfile_fstab_entry}" /etc/fstab; then
    echo "${swapfile_fstab_entry}" | sudo tee --append /etc/fstab
  fi
}

function configure_tpm2_non_root_disk_unlock() {
  echo "Don't use this function" && exit 1

  # Add tpm2 as a method to open the drive on boot
  # For lines with encrypted disks (with `_crypt UUID`) add `,tpm2-device=auto`
  # to the last parameter
  sudo sed --in-place --expression='/_crypt UUID/s/[ \t]*$/,tpm2-device=auto/' /etc/crypttab
  sudo update-initramfs -u

  # Actually allow tmp2 to unlock the drive
  # replace UNSET_DEVICE with something like nvme0n1p3 (if above you had nvme0n1p3_crypt)
  # For info on slots:
  # sudo systemd-cryptenroll /dev/nvme0n1p3
  # For wiping unused slot
  # sudo systemd-cryptenroll --wipe-slot=1 /dev/nvme0n1p3
  sudo systemd-cryptenroll --tpm2-device=auto --tpm2-pcrs=7 /dev/nvme0n1p3
}

function config_global_start() {
  print_and_run copy_global_configs
  print_and_run update_locales
  print_and_run enable_32_bit_architecture
}

function config_global_rest() {
  print_and_run regenerate_grub_post_config_copy
  print_and_run reconfigure_tlp_post_config_copy
  print_and_run add_user_to_groups
  print_and_run create_swap_file
  print_and_run enable_unattended_upgrades
}

function config_global_main() {
  set -euo pipefail

  # Only the part that is not used in install_packages
  print_and_run config_global_rest
}

if [[ $# -ne 1 ]] || [[ ${1} != "--source-only" ]]; then
  config_global_main "${@}"
fi
