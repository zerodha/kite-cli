#!/bin/sh
set -eu

RELEASES=https://github.com/zerodha/kite-cli/releases

fail() {
    printf 'kite install: %s\n' "$*" >&2
    exit 1
}

case "$(uname -s)" in
    Linux) os=unknown-linux-musl ;;
    Darwin) os=apple-darwin ;;
    *) fail "unsupported operating system: $(uname -s). Use scripts/install.ps1 on Windows." ;;
esac
case "$(uname -m)" in
    x86_64|amd64) arch=x86_64 ;;
    aarch64|arm64) arch=aarch64 ;;
    *) fail "unsupported CPU architecture: $(uname -m). Releases support x86_64 and aarch64." ;;
esac
# Under Rosetta, uname says x86_64 on Apple Silicon, and so it does for every
# process that a translated `kite upgrade` starts. Intel Macs lack this key.
if [ "$os-$arch" = apple-darwin-x86_64 ] &&
    [ "$(PATH="${PATH:-}:/usr/sbin" sysctl -n hw.optional.arm64 2>/dev/null)" = 1 ]; then
    arch=aarch64
fi
target=$arch-$os

command -v curl >/dev/null 2>&1 || fail "curl is required."
command -v tar >/dev/null 2>&1 || fail "tar is required."
if command -v sha256sum >/dev/null 2>&1; then
    hash_file() { sha256sum "$1" | awk '{print $1}'; }
elif command -v shasum >/dev/null 2>&1; then
    hash_file() { shasum -a 256 "$1" | awk '{print $1}'; }
else
    fail "sha256sum or shasum is required."
fi

# GitHub redirects /releases/latest to /releases/tag/<tag>, so no API call is needed.
if [ -n "${KITE_VERSION:-}" ]; then
    tag=v${KITE_VERSION#v}
else
    latest=$(curl --proto '=https' --tlsv1.2 -fsSLI -o /dev/null -w '%{url_effective}' "$RELEASES/latest") || fail "could not find the latest release."
    tag=${latest##*/}
fi
case "$tag" in v[0-9]*) ;; *) fail "invalid release tag: $tag." ;; esac
case "$tag" in *[!A-Za-z0-9.+_-]*) fail "invalid release tag: $tag." ;; esac

tmp=$(mktemp -d "${TMPDIR:-/tmp}/kite-install.XXXXXX") || fail "could not create a temporary directory."
trap 'rm -rf "$tmp"' EXIT HUP INT TERM

archive="kite-${tag#v}-$target.tar.gz"
curl --proto '=https' --tlsv1.2 -fsSL "$RELEASES/download/$tag/$archive" -o "$tmp/$archive" || fail "could not download $archive."
curl --proto '=https' --tlsv1.2 -fsSL "$RELEASES/download/$tag/checksums.txt" -o "$tmp/checksums.txt" || fail "could not download checksums.txt."
expected=$(awk -v name="$archive" '$2 == name || $2 == "*" name {print $1; found=1} END {if (!found) exit 1}' "$tmp/checksums.txt") || fail "checksums.txt has no entry for $archive."
[ "$expected" = "$(hash_file "$tmp/$archive")" ] || fail "SHA-256 check failed for $archive."

if [ -n "${KITE_INSTALL_DIR:-}" ]; then
    install_dir=$KITE_INSTALL_DIR
elif [ "$(id -u)" = 0 ]; then
    # Root installs for everyone, as in a container. Nobody else gets a system
    # directory, so an install never needs sudo, now or for an upgrade.
    install_dir=/usr/local/bin
else
    [ -n "${HOME:-}" ] || fail "HOME is not set. Set KITE_INSTALL_DIR to a directory you can write to."
    install_dir=$HOME/.local/bin
    for preferred in "$HOME/.local/bin" "$HOME/.cargo/bin"; do
        case ":${PATH:-}:" in *":$preferred:"*)
            if [ -d "$preferred" ] && [ -w "$preferred" ]; then install_dir=$preferred; break; fi
        esac
    done
fi
mkdir -p "$install_dir" || fail "cannot create install directory: $install_dir."
[ -w "$install_dir" ] || fail "install directory is not writable: $install_dir."
tar -xzf "$tmp/$archive" -C "$tmp" kite || fail "could not extract kite from $archive."
target_file=$install_dir/kite
[ ! -L "$target_file" ] || fail "refusing to replace symlink: $target_file."
[ ! -d "$target_file" ] || fail "install target is a directory: $target_file."
staged=
trap 'rm -rf "$tmp"; [ -z "$staged" ] || rm -f "$staged"' EXIT HUP INT TERM
staged=$(mktemp "$install_dir/.kite-install.XXXXXX") || fail "could not create a staging file in $install_dir."
cp "$tmp/kite" "$staged" || fail "could not stage kite in $install_dir."
chmod 755 "$staged" || fail "could not set permissions on $staged."
mv -f "$staged" "$target_file" || fail "could not install kite to $target_file."
printf 'Installed kite %s to %s/kite\n' "$tag" "$install_dir"
case ":${PATH:-}:" in
    *":$install_dir:"*) ;;
    *)
        printf '\n%s is not on your PATH. To add it, run this and open a new terminal:\n\n' "$install_dir"
        case "${SHELL:-}" in
            */fish) printf "  fish_add_path '%s'\n" "$install_dir" ;;
            */zsh) printf "  echo 'export PATH=\"%s:\$PATH\"' >> ~/.zshrc\n" "$install_dir" ;;
            */bash)
                profile=.bashrc
                [ "$os" != apple-darwin ] || profile=.bash_profile
                printf "  echo 'export PATH=\"%s:\$PATH\"' >> ~/%s\n" "$install_dir" "$profile"
                ;;
            *) printf "  echo 'export PATH=\"%s:\$PATH\"' >> ~/.profile\n" "$install_dir" ;;
        esac
        ;;
esac
other=$(command -v kite || :)
case "$other" in
    ''|"$target_file") ;;
    *) printf '\nAnother kite comes first on your PATH: %s\nRemove it to use the one just installed.\n' "$other" ;;
esac
