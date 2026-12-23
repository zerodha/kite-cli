# winget

`Zerodha.KiteCLI` is not in
[microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs) yet.
`template/` holds the manifests for its first submission. After that merges,
winget-pkgs is the source of truth: the `winget` job in
`.github/workflows/release.yml` runs `komac update` for each stable tag, which
copies the previous manifest and changes only the version, URL, checksum,
release date and release notes URL. Edit metadata such as the description in
winget-pkgs, not here. Then delete `template/`.

## First submission

Submit the first stable release in which `kite upgrade` refuses a binary that
winget installed. Never submit 0.2.8 or older: their `kite upgrade` does not
recognise a winget install and could overwrite winget's copy.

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

2. Fork `microsoft/winget-pkgs` from the bot account described below, and copy
   `dist/winget/manifests` over `manifests` in the fork.
3. On Windows, check the manifests and install from them, with the version from
   step 1:

   ```powershell
   winget settings --enable LocalManifestFiles
   winget validate --manifest manifests\z\Zerodha\KiteCLI\X.Y.Z
   winget install --manifest manifests\z\Zerodha\KiteCLI\X.Y.Z
   kite --version
   kite upgrade --version X.Y.Z   # must refuse and name winget
   ```

4. Open a pull request to `microsoft/winget-pkgs` and fill in its checklist.
   The validation pipeline installs the package in a VM and scans it.

## After the first submission merges

Add the repository secret `WINGET_TOKEN`. Do not add it earlier: `komac update`
only works for a package that already exists.

Use a classic personal access token with the `public_repo` scope from a
dedicated bot account that owns the winget-pkgs fork and belongs to no
organisation. `public_repo` can write to every public repository the account can
push to, so never use a personal or Zerodha member account.

Without the secret, or when a submission fails, the `winget` job leaves a
warning on the release run and the run stays green. Submit that version by hand
with `komac update`. Prereleases (tags with a `-`) are never submitted.

Then add the public install instructions.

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
- Windows users can install `kite` with `winget install Zerodha.KiteCLI`. Each stable release is submitted to winget automatically.
```

## Runtime dependency

The package depends on `Microsoft.VCRedist.2015+.x64` because `kite.exe` links
`VCRUNTIME140.dll`. If the Windows build switches to a static CRT, remove that
dependency in winget-pkgs.
