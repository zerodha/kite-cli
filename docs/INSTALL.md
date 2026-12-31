# Installation

Install the latest release of `kite` on **Linux** and **macOS**:

```sh
curl -fsSL https://raw.githubusercontent.com/zerodha/kite-cli/main/scripts/install.sh | sh
```

Or install it with [Homebrew](https://brew.sh) from [Zerodha's tap](https://github.com/zerodha/homebrew-tap):

```sh
brew install zerodha/tap/kite
```

You can also browse and download release archives directly at [github.com/zerodha/kite-cli/releases](https://github.com/zerodha/kite-cli/releases).

On **Windows x86_64**, run this command in PowerShell:

```powershell
irm https://raw.githubusercontent.com/zerodha/kite-cli/main/scripts/install.ps1 | iex
```

The Windows installer verifies the archive checksum, installs to a user-writable directory, and adds that directory to the user `PATH`. Open a new terminal after installation.

## Supported platforms

| Operating system | Architectures | Notes |
| :--- | :--- | :--- |
| **Linux** | `x86_64`, `aarch64` | Statically linked (`musl`); no `glibc` dependency |
| **macOS** | `x86_64` (Intel), `aarch64` (Apple Silicon) | Native Mach-O binaries |
| **Windows** | `x86_64` | Native MSVC binary |

## How the installer works

1. **Platform detection** — The shell installer detects `Linux` or `Darwin`, and picks the native build on Apple Silicon even when the terminal runs under Rosetta; Windows uses `scripts/install.ps1` for the x86_64 MSVC build.
2. **Checksum verification** — Downloads the release archive alongside `checksums.txt` and verifies the SHA-256 digest before extracting the `kite` binary.
3. **Install location** — Selects a writable directory in the following order:
   - `$KITE_INSTALL_DIR` (if explicitly set in your environment)
   - `~/.local/bin` (if writable and already on `PATH`)
   - `~/.cargo/bin` (if writable and already on `PATH`)
   - `~/.local/bin` (fallback; prints the command that adds it to your `PATH`)

The installer never needs `sudo`. Only if you run it as root, as in a container, it installs to `/usr/local/bin`.

For safety, the installer never installs into the current working directory and refuses to replace a `kite` that is a symlink or a directory.

To install a specific version, set `KITE_VERSION` (shell) or pass `-Version` (PowerShell):

```sh
curl -fsSL https://raw.githubusercontent.com/zerodha/kite-cli/main/scripts/install.sh | KITE_VERSION=0.1.0 sh
```

## Upgrading

```sh
kite upgrade --check            # report whether a newer release exists
kite upgrade                    # upgrade to the latest release
kite upgrade --version 0.2.1    # install a specific release, including an older one
```

`kite doctor` also reports when a newer release is available.

`kite upgrade` downloads the installer from the target release's tag and runs it with `KITE_VERSION` and `KITE_INSTALL_DIR` set to the directory of the running `kite`, so it replaces that binary in place. It refuses binaries in the Nix store, installed by winget, or reached through a symlink: upgrade those with your package manager, such as `brew upgrade kite` or `winget upgrade Zerodha.KiteCLI`. On Windows, a running `kite.exe` cannot be replaced, so `kite upgrade` prints the PowerShell command to run after `kite` exits.

Re-running the install command also upgrades. Without `KITE_INSTALL_DIR` it picks a directory as described above, which may differ from where your current `kite` lives. If both directories are on `PATH`, whichever comes first wins, and the old binary can shadow the new one. Check with `command -v kite` and `kite --version`.

## Verify your installation

After installing, launch the full-screen terminal UI directly:

```sh
kite
```

If you aren't signed in yet, `kite` opens an interactive sign-in screen inside the UI.

To sign in from the shell for non-interactive CLI commands and verify your setup:

```sh
kite auth login
kite doctor
```

- `kite auth login` prompts for your Kite user ID, password, and 2FA code in the terminal (the TUI and CLI share the same session).
- `kite doctor` verifies your configuration and active session.

## Check who built a release

Archives in releases after 0.2.11 carry a GitHub attestation, a signed record that this repository's release workflow built them. Download the archive for your platform from the [releases page](https://github.com/zerodha/kite-cli/releases) and check it with the [GitHub CLI](https://cli.github.com):

```sh
gh attestation verify kite-VERSION-PLATFORM.tar.gz --repo zerodha/kite-cli \
    --signer-workflow zerodha/kite-cli/.github/workflows/release.yml
```

The Windows archive ends in `.zip`. The installers check only the checksum.

In releases after 0.3.4, `kite.exe` is also signed. This PowerShell command shows `Valid` and `Zerodha Broking Limited`:

```powershell
Get-AuthenticodeSignature (Get-Command kite).Source | Format-List Status, SignerCertificate
```

## Reporting issues & security

Report security problems as described in the [security policy](https://github.com/zerodha/kite-cli/blob/main/SECURITY.md), not in a public issue.

When reporting a bug, include:

- The output of `kite --version`
- The exact CLI command or TUI steps to reproduce
- What you expected vs. what happened
- Your operating system and terminal emulator

> [!CAUTION]
> Redact personal account details from screenshots before sharing. **Never share your password, two-factor codes, or `config.json`.** Your `config.json` contains a live access token; if it is ever exposed, run `kite auth logout` immediately to revoke the token.

[Back to documentation](README.md)
