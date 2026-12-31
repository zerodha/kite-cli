# winget

`Zerodha.KiteCLI` is not in
[microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs) yet.
`template/` holds the manifests for its first submission. After that merges,
winget-pkgs is the source of truth: edit metadata such as the description
there, not here, and delete `template/`. Each later stable release is submitted
by hand with [komac](https://github.com/russellbanks/Komac).

## First submission

Submit the first stable release with a signed `kite.exe`. Never submit 0.2.8 or
older: their `kite upgrade` does not recognise a winget install and could
overwrite winget's copy.

`template/` uses manifest schema 1.28.0. If the
[pull request template](https://github.com/microsoft/winget-pkgs/blob/master/.github/PULL_REQUEST_TEMPLATE.md)
of winget-pkgs names a newer one, update it first.

1. After that release is published, fill in the template from the repository
   root. The checksum comes from the release's `checksums.txt`:

   ```bash
   (
   set -euo pipefail
   version=X.Y.Z   # the release to submit, without the v
   out=dist/winget/manifests/z/Zerodha/KiteCLI/$version
   sha256=$(gh release download "v$version" -R zerodha/kite-cli -p checksums.txt -O - |
     awk -v name="kite-$version-x86_64-pc-windows-msvc.zip" '$2 == name {print toupper($1)}')
   date=$(gh release view "v$version" -R zerodha/kite-cli --json publishedAt -q '.publishedAt[:10]')
   [[ $sha256 =~ ^[0-9A-F]{64}$ ]]
   mkdir -p "$out"
   for file in packaging/winget/template/*.yaml; do
     sed -e "s/__VERSION__/$version/g" -e "s/__SHA256__/$sha256/" \
       -e "s/__RELEASE_DATE__/$date/" "$file" > "$out/${file##*/}"
   done
   )
   ```

2. On Windows, check the manifests and install from them. Copy
   `dist/winget/manifests` there and use the version from step 1. The first
   command needs an administrator PowerShell:

   ```powershell
   winget settings --enable LocalManifestFiles
   winget validate --manifest manifests\z\Zerodha\KiteCLI\X.Y.Z
   winget install --manifest manifests\z\Zerodha\KiteCLI\X.Y.Z
   kite --version
   kite upgrade --version X.Y.Z   # must refuse and name winget
   ```

3. Fork winget-pkgs once, then open the pull request:

   ```bash
   gh repo fork microsoft/winget-pkgs --clone=false
   GITHUB_TOKEN=$(gh auth token) komac submit dist/winget/manifests/z/Zerodha/KiteCLI/X.Y.Z
   ```

4. Fill in the checklist on the pull request, and accept Microsoft's
   Contributor License Agreement when its bot asks. It cannot merge without it.
   The validation pipeline installs the package in a VM and scans it, then a
   moderator reviews it.

## Later releases

After the first submission merges, run this for each stable release, never for a
prerelease (a tag with a `-`):

```bash
version=X.Y.Z   # the release to submit, without the v
GITHUB_TOKEN=$(gh auth token) komac update Zerodha.KiteCLI \
  --version "$version" \
  --urls "https://github.com/zerodha/kite-cli/releases/download/v$version/kite-$version-x86_64-pc-windows-msvc.zip" \
  --release-notes-url "https://github.com/zerodha/kite-cli/releases/tag/v$version"
```

It copies the previous manifest, changes only what differs in the new release,
and shows the result before it opens a pull request.

## Install instructions

After the first submission merges, add the public install instructions.

In `README.md`, after the PowerShell install command:

````markdown
Or install it with [winget](https://learn.microsoft.com/windows/package-manager/winget/):

```powershell
winget install Zerodha.KiteCLI
```
````

In `docs/INSTALL.md`, before `## Supported platforms`:

````markdown
You can also install it with [winget](https://learn.microsoft.com/windows/package-manager/winget/), which installs the Microsoft Visual C++ Redistributable if it is missing:

```powershell
winget install Zerodha.KiteCLI
```
````

In `CHANGELOG.md`, under `### Added` in `[Unreleased]`:

```markdown
- Windows users can install `kite` with `winget install Zerodha.KiteCLI`.
```

## Runtime dependency

The package depends on `Microsoft.VCRedist.2015+.x64` because `kite.exe` links
`VCRUNTIME140.dll`. If the Windows build switches to a static CRT, remove that
dependency in winget-pkgs.
