## Installation

```bash
git clone --no-checkout https://github.com/wdomitrz/dotfiles_public
mv dotfiles_public/.git ~/
rm -rf dotfiles_public
git -C ~ checkout -- .
~/.local/bin/install_scripts/main.sh
```

`git checkout` overwrites any existing files the repository tracks (e.g. `~/.bashrc`), and `mv` fails if `~/.git` already exists — back anything up you want to keep first.

## Compatibility

Compatible with [Debian stable](https://www.debian.org/releases/stable/).
