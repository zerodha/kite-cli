"""Behavior checks for the release installer using isolated command fixtures."""

from __future__ import annotations

import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import tarfile
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
INSTALLER = ROOT / "scripts/install.sh"
TAG = "v0.1.0"
# NixOS keeps the installer's tools outside /usr/bin and /bin.
TOOLS = [shutil.which(tool) for tool in ("awk", "cp", "gzip", "rm", "sha256sum", "shasum", "tar")]
SYSTEM_PATH = ":".join(dict.fromkeys(["/usr/bin", "/bin", *(os.path.dirname(tool) for tool in TOOLS if tool)]))


class InstallTests(unittest.TestCase):
    def run_installer(
        self,
        *,
        version: str | None = None,
        bad_checksum: bool = False,
        system: str = "Linux",
        machine: str = "x86_64",
        managed_symlink: bool = False,
        directory_target: bool = False,
        use_default_destination: bool = False,
        on_path: bool = True,
        shell: str = "/bin/sh",
        other_kite: bool = False,
        rosetta: bool = False,
    ) -> tuple[subprocess.CompletedProcess[str], Path, tempfile.TemporaryDirectory]:
        class KeepTemp(tempfile.TemporaryDirectory):
            def __exit__(self, exc_type, exc_value, traceback):
                return False

        temporary = KeepTemp()
        with temporary as directory:
            root = Path(directory)
            commands = root / "commands"
            commands.mkdir()
            home = root / "home"
            home.mkdir()
            install_dir = root / "home" / ".local" / "bin"
            install_dir.mkdir(parents=True)
            fixture_releases = root / "releases"
            fixture_releases.mkdir()
            payload = root / "kite"
            payload.write_text("#!/bin/sh\nprintf 'kite fixture\\n'\n")
            payload.chmod(0o755)
            target_arch = "aarch64" if rosetta else {"arm64": "aarch64", "amd64": "x86_64"}.get(machine, machine)
            target = f"{target_arch}-{'apple-darwin' if system == 'Darwin' else 'unknown-linux-musl'}"
            archive_name = f"kite-{TAG.removeprefix('v')}-{target}.tar.gz"
            archive_path = fixture_releases / archive_name
            with tarfile.open(archive_path, "w:gz") as archive:
                archive.add(payload, arcname="kite")
            digest = hashlib.sha256(archive_path.read_bytes()).hexdigest()
            if bad_checksum:
                digest = "0" * 64
            (fixture_releases / "checksums.txt").write_text(f"{digest}  {archive_name}\n")

            curl_log = root / "curl.log"
            curl = commands / "curl"
            curl.write_text(
                "#!/bin/sh\n"
                "printf '%s\\n' \"$*\" >> \"$CURL_LOG\"\n"
                "out=; url=\n"
                "while [ $# -gt 0 ]; do case $1 in -o) out=$2; shift 2;; -w) shift 2;; --proto) shift 2;; --tlsv1.2) shift;; -*) shift;; *) url=$1; shift;; esac; done\n"
                "case $url in\n"
                f"  */releases/latest) printf '%s' \"${{url%/latest}}/tag/{TAG}\" ;;\n"
                "  */releases/download/*/checksums.txt) cp \"$FIXTURE_RELEASES/checksums.txt\" \"$out\" ;;\n"
                f"  */releases/download/{TAG}/{archive_name}) cp \"$FIXTURE_RELEASES/{archive_name}\" \"$out\" ;;\n"
                "  *) exit 22 ;;\n"
                "esac\n"
            )
            curl.chmod(0o755)
            uname = commands / "uname"
            uname.write_text(
                "#!/bin/sh\ncase \"$1\" in -s) printf '%s\\n' \"$UNAME_SYSTEM\";; -m) printf '%s\\n' \"$UNAME_MACHINE\";; esac\n"
            )
            uname.chmod(0o755)
            sysctl = commands / "sysctl"
            sysctl.write_text(
                "#!/bin/sh\n"
                + ('[ "$*" = "-n hw.optional.arm64" ] && echo 1\n' if rosetta else "echo 'unknown oid' >&2; exit 1\n")
            )
            sysctl.chmod(0o755)
            # The tests may run as root, which installs to /usr/local/bin.
            user_id = commands / "id"
            user_id.write_text("#!/bin/sh\nprintf '1000\\n'\n")
            user_id.chmod(0o755)
            if other_kite:
                shutil.copy(payload, commands / "kite")
            if managed_symlink:
                (install_dir / "kite").symlink_to(root / "managed-kite")
            if directory_target:
                (install_dir / "kite").mkdir()
            env = {
                "PATH": f"{commands}:{install_dir}:{SYSTEM_PATH}" if use_default_destination and on_path else f"{commands}:{SYSTEM_PATH}",
                "HOME": str(home),
                "TMPDIR": str(root),
                "FIXTURE_RELEASES": str(fixture_releases),
                "CURL_LOG": str(curl_log),
                "UNAME_SYSTEM": system,
                "UNAME_MACHINE": machine,
                "SHELL": shell,
            }
            if not use_default_destination:
                env["KITE_INSTALL_DIR"] = str(install_dir)
            if version is not None:
                env["KITE_VERSION"] = version
            result = subprocess.run(
                ["sh", str(INSTALLER)], cwd=ROOT, env=env,
                capture_output=True, text=True, check=False,
            )
            return result, install_dir, temporary

    def test_installs_latest_release(self) -> None:
        result, install_dir, temporary = self.run_installer()
        self.addCleanup(temporary.cleanup)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(f"Installed kite {TAG}", result.stdout)
        self.assertTrue((install_dir / "kite").is_file())

    def test_installs_pinned_version_with_or_without_v(self) -> None:
        for version in ("0.1.0", "v0.1.0"):
            with self.subTest(version=version):
                result, install_dir, temporary = self.run_installer(version=version)
                self.addCleanup(temporary.cleanup)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertIn(f"Installed kite {TAG}", result.stdout)

    def test_missing_pinned_version_fails(self) -> None:
        result, install_dir, temporary = self.run_installer(version="9.9.9")
        self.addCleanup(temporary.cleanup)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("could not download kite-9.9.9-", result.stderr)
        self.assertFalse((install_dir / "kite").exists())

    def test_uses_writable_personal_bin_on_path_by_default(self) -> None:
        result, install_dir, temporary = self.run_installer(use_default_destination=True)
        self.addCleanup(temporary.cleanup)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(str(install_dir), result.stdout)
        self.assertTrue((install_dir / "kite").is_file())

    def test_installs_to_the_home_directory_and_prints_how_to_add_it_to_path(self) -> None:
        for system, shell, profile in (
            ("Darwin", "/bin/zsh", ">> ~/.zshrc"),
            ("Darwin", "/bin/bash", ">> ~/.bash_profile"),
            ("Linux", "/bin/bash", ">> ~/.bashrc"),
            ("Linux", "/usr/bin/fish", "fish_add_path"),
            ("Linux", "/bin/ash", ">> ~/.profile"),
        ):
            with self.subTest(system=system, shell=shell):
                result, install_dir, temporary = self.run_installer(
                    use_default_destination=True, on_path=False, system=system, shell=shell,
                )
                self.addCleanup(temporary.cleanup)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertTrue((install_dir / "kite").is_file())
                command = next(line for line in result.stdout.splitlines() if profile in line)
                self.assertIn(str(install_dir), command)
                if profile.startswith(">>"):
                    # The printed command must write a line that really adds the directory.
                    home = install_dir.parents[1]
                    subprocess.run(["sh", "-c", command], env={"HOME": str(home)}, check=True)
                    script = f'. "$HOME/{profile.removeprefix(">> ~/")}"; command -v kite'
                    found = subprocess.run(
                        ["sh", "-c", script], env={"HOME": str(home), "PATH": SYSTEM_PATH},
                        capture_output=True, text=True, check=True,
                    )
                    self.assertEqual(found.stdout.strip(), str(install_dir / "kite"))

    def test_names_another_kite_that_comes_first_on_path(self) -> None:
        for other_kite in (False, True):
            with self.subTest(other_kite=other_kite):
                result, _, temporary = self.run_installer(
                    use_default_destination=True, other_kite=other_kite,
                )
                self.addCleanup(temporary.cleanup)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual("commands/kite" in result.stdout, other_kite, result.stdout)
                self.assertNotIn("not on your PATH", result.stdout)

    def test_rejects_checksum_mismatch_before_install(self) -> None:
        result, install_dir, temporary = self.run_installer(bad_checksum=True)
        self.addCleanup(temporary.cleanup)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("SHA-256 check failed", result.stderr)
        self.assertFalse((install_dir / "kite").exists())

    def test_macos_arm_uses_aarch64_target(self) -> None:
        result, install_dir, temporary = self.run_installer(system="Darwin", machine="arm64")
        self.addCleanup(temporary.cleanup)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue((install_dir / "kite").is_file())

    def test_macos_intel_uses_x86_64_target(self) -> None:
        result, install_dir, temporary = self.run_installer(system="Darwin", machine="x86_64")
        self.addCleanup(temporary.cleanup)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue((install_dir / "kite").is_file())

    def test_macos_rosetta_shell_uses_aarch64_target(self) -> None:
        result, install_dir, temporary = self.run_installer(system="Darwin", machine="x86_64", rosetta=True)
        self.addCleanup(temporary.cleanup)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue((install_dir / "kite").is_file())

    def test_refuses_to_replace_managed_symlink(self) -> None:
        result, install_dir, temporary = self.run_installer(managed_symlink=True)
        self.addCleanup(temporary.cleanup)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("refusing to replace symlink", result.stderr)
        self.assertTrue((install_dir / "kite").is_symlink())

    def test_refuses_to_install_over_directory(self) -> None:
        result, install_dir, temporary = self.run_installer(directory_target=True)
        self.addCleanup(temporary.cleanup)
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertIn("install target is a directory", result.stderr)
        self.assertNotIn("Installed kite", result.stdout)
        self.assertEqual(list((install_dir / "kite").iterdir()), [])
        self.assertEqual(list(install_dir.iterdir()), [install_dir / "kite"])

    def test_sh_installer_points_windows_to_powershell_installer(self) -> None:
        result, _, temporary = self.run_installer(system="Windows_NT")
        self.addCleanup(temporary.cleanup)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("scripts/install.ps1", result.stderr)

    def test_curl_enforces_https_and_tls12(self) -> None:
        result, install_dir, temporary = self.run_installer()
        self.addCleanup(temporary.cleanup)
        self.assertEqual(result.returncode, 0, result.stderr)
        curl_log = install_dir.parents[2] / "curl.log"
        lines = [line for line in curl_log.read_text().splitlines() if line]
        self.assertEqual(len(lines), 3, lines)
        for line in lines:
            self.assertIn("--proto =https", line)
            self.assertIn("--tlsv1.2", line)

    def test_installer_uses_exclusive_mktemp_staging_file(self) -> None:
        result, install_dir, temporary = self.run_installer()
        self.addCleanup(temporary.cleanup)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual([p.name for p in install_dir.iterdir()], ["kite"])
        script = INSTALLER.read_text()
        self.assertIn('mktemp "$install_dir/.kite-install.XXXXXX"', script)
        self.assertNotIn(".kite-install.$$", script)


if __name__ == "__main__":
    unittest.main()
