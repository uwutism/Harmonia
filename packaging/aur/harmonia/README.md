# Publishing Harmonia to AUR

This directory contains a ready-to-publish Arch Linux User Repository (AUR) package for **Harmonia** (`harmonia`).

## Before pushing to AUR

1. **Tag the release containing Linux fixes** on GitHub (e.g. `v0.2.1`), matching `pkgver` in `PKGBUILD`.
2. **Generate the real SHA-256 checksum and regenerate `.SRCINFO`** on an Arch Linux machine (or container with `pacman-contrib` / `makepkg`):
   ```bash
   cd packaging/aur/harmonia
   updpkgsums
   makepkg --printsrcinfo > .SRCINFO
   makepkg -si   # optional local build & install test
   ```
   *(AUR rejects `sha256sums = SKIP` for non-VCS release tarballs, so replace `SKIP` with the real tarball hash before pushing.)*
3. **Register your SSH key on AUR:**
   - Generate a key if needed: `ssh-keygen -t ed25519 -f ~/.ssh/aur -C "harmonia-aur"`
   - Add `~/.ssh/aur.pub` at https://aur.archlinux.org/account/
   - Add to `~/.ssh/config`:
     ```text
     Host aur.archlinux.org
       IdentityFile ~/.ssh/aur
       User aur
     ```
4. **Push to the AUR Git repository:**
   ```bash
   git clone ssh://aur@aur.archlinux.org/harmonia.git /tmp/harmonia-aur
   cp PKGBUILD .SRCINFO /tmp/harmonia-aur/
   cd /tmp/harmonia-aur
   git add PKGBUILD .SRCINFO
   git commit -m "Initial upload: harmonia 0.2.1"
   git push -u origin master
   ```

## Note on AUR package naming

- `harmonia` builds from the source release tarball (recommended).
- `harmonia-git` would track `main` directly if you want a VCS package later.
