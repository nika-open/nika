#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Render real release notes without touching the caller's changelog."""
import pathlib
import subprocess
import tempfile
import unittest

SCRIPT = pathlib.Path(__file__).resolve().parents[1] / "render-notes.sh"


class ReleaseNotes(unittest.TestCase):
    def render(self, section: str, version: str = "0.121.0") -> str:
        with tempfile.TemporaryDirectory() as scratch:
            path = pathlib.Path(scratch) / "CHANGELOG.md"
            source = f"# Changelog\n\n## [{version}]\n\n{section}\n\n## [0.120.3]\nOLD\n"
            path.write_text(source)
            result = subprocess.run(
                ["bash", str(SCRIPT), f"v{version}"], cwd=scratch,
                text=True, capture_output=True, check=True,
            ).stdout
            self.assertEqual(path.read_text(), source)
            self.assertNotIn("OLD", result)
            self.assertIn("## Install", result)
            self.assertIn("## Provenance", result)
            return result

    def test_stable_install_offers_brew_and_the_script(self):
        result = self.render("- Stable.")
        self.assertIn("brew install nika-open/tap/nika", result)
        self.assertIn("curl -LsSf https://nika.sh/install.sh | sh   # script install", result)

    def test_prerelease_install_pins_its_version(self):
        result = self.render("- Preview.", "0.123.0-preview.1")
        install = result.split("## Install", 1)[1].split("## Verify", 1)[0]
        self.assertNotIn("brew install", install)
        self.assertNotIn("install.sh | sh   #", install)
        self.assertIn("install.sh | sh -s -- --version 0.123.0-preview.1", install)
        self.assertIn("ghcr.io/nika-open/nika:0.123.0-preview.1", install)
        self.assertIn("pre-release", install)

    def test_verify_covers_the_release_the_manifests_the_executable_and_the_image(self):
        for version in ("0.121.0", "0.123.0-preview.1"):
            with self.subTest(version=version):
                result = self.render("- Proven.", version)
                verify = result.split("## Verify", 1)[1].split("## Provenance", 1)[0]
                tag = f"v{version}"
                for line in (
                        f"gh release verify {tag} --repo nika-open/nika",
                        f"gh release verify-asset {tag} nika-<platform>-{version}.tar.gz",
                        "gh attestation verify SHA256SUMS --repo nika-open/nika",
                        'gh attestation verify "$(command -v nika)" --repo nika-open/nika',
                        "gh attestation verify oci://ghcr.io/nika-open/nika@NIKA_IMAGE_DIGEST",
                        f"--source-uri github.com/nika-open/nika --source-tag {tag}"):
                    self.assertIn(line, verify)
                install = result.split("## Install", 1)[1].split("## Verify", 1)[0]
                self.assertIn(f"ghcr.io/nika-open/nika:{version}@NIKA_IMAGE_DIGEST", install)
                self.assertIn("BINARY-SHA256SUMS", install)
                # The digest marker owns this token everywhere in the body.
                self.assertNotIn("nika-ghcr-digest:", result)
                self.assertIn("This release is immutable", result)

    def test_small_section_is_preserved(self):
        self.assertIn("- Preserve the user's columns.",
                      self.render("- Preserve the user's columns."))

    def test_oversized_section_links_complete_tagged_source(self):
        for text in ("x" * 133392, "🦋" * 20000):
            with self.subTest(bytes=len(text.encode())):
                result = self.render(text)
                self.assertLess(len(result.encode()), 64000)
                self.assertIn("/blob/v0.121.0/CHANGELOG.md", result)
                self.assertNotIn(text, result)

    def test_large_release_preserves_its_curated_introduction(self):
        intro = "Pair SDK 0.121.0 with this engine. Keep old histories when rolling back."
        result = self.render(intro + "\n\n### Fixed\n" + "x" * 133392)
        self.assertIn(intro, result)
        self.assertIn("/blob/v0.121.0/CHANGELOG.md", result)


if __name__ == "__main__":
    unittest.main()
