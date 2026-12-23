# winget

`manifests/` holds the first submission of `Zerodha.KiteCLI` to
[microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs), in the same
layout as that repository. After it merges, winget-pkgs is the source of truth:
the `winget` job in `.github/workflows/release.yml` runs `komac update` for each
stable tag, which copies the previous manifest and changes only the version,
URL, checksum, release date and release notes URL. Edit metadata such as the
description in winget-pkgs, not here.

## First submission

1. Fork `microsoft/winget-pkgs`.
2. Copy `manifests/z/Zerodha/KiteCLI/<version>` to the same path in the fork,
   and update the version, URL, `InstallerSha256` (from the release's
   `checksums.txt`, uppercase) and `ReleaseDate` if a newer release exists.
3. On Windows, check the manifests and install from them:

   ```powershell
   winget settings --enable LocalManifestFiles
   winget validate --manifest manifests\z\Zerodha\KiteCLI\0.2.8
   winget install --manifest manifests\z\Zerodha\KiteCLI\0.2.8
   kite --version
   ```

4. Open a pull request to `microsoft/winget-pkgs` and fill in its checklist.
   The validation pipeline installs the package in a VM and scans it.

## Automatic updates

Add a repository secret `WINGET_TOKEN`: a classic personal access token with
the `public_repo` scope, from an account that owns a fork of
`microsoft/winget-pkgs`. Without it, the `winget` job skips the submission and
leaves a warning on the release run. Prereleases (tags with a `-`) are never
submitted.

The package depends on `Microsoft.VCRedist.2015+.x64` because `kite.exe` links
`VCRUNTIME140.dll`. If the Windows build switches to a static CRT, remove that
dependency in winget-pkgs.
