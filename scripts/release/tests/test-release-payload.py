#!/usr/bin/env python3
"""Hermetic source-selection and stable release-ID download regressions."""

import hashlib
import io
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[3]
SCRIPTS = ROOT / "scripts/release"
TAG = "v9.9.9"
SHA = "2" * 40
PLATFORMS = ("macos-arm64", "macos-x64", "linux-arm64", "linux-x64")
NATIVES = [f"nika-{p}-9.9.9.tar.gz" for p in PLATFORMS]
EXECUTABLES = [f"nika-{p}-9.9.9/nika" for p in PLATFORMS]
BINARY = "BINARY-SHA256SUMS"
NPM = "nika-open-nika-check-wasm-9.9.9.tgz"
NAMES = [*NATIVES, "SHA256SUMS", BINARY, NPM, NPM + ".sha256"]
LEGACY_NAMES = [*NATIVES, "SHA256SUMS", NPM, NPM + ".sha256", "multiple.intoto.jsonl"]


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def archive(path, members):
    """Write a gzip tarball from (name, bytes, type) members."""
    with tarfile.open(path, "w:gz") as bundle:
        for name, data, kind in members:
            info = tarfile.TarInfo(name)
            info.type = kind
            info.mode = 0o755
            if kind == tarfile.SYMTYPE:
                info.linkname = data.decode()
                bundle.addfile(info)
            else:
                info.size = len(data)
                bundle.addfile(info, io.BytesIO(data))


def release_archive(path, executable):
    """The release layout: `nika` at the root, then `completions/`."""
    archive(path, [("nika", executable, tarfile.REGTYPE),
                   ("completions/nika.bash", b"complete -F _nika nika\n", tarfile.REGTYPE)])


def write_manifests(directory, executables):
    def checksum(name):
        return sha256((directory / name).read_bytes()) + "  " + name + "\n"
    (directory / "SHA256SUMS").write_text("".join(checksum(n) for n in NATIVES))
    # Computed here, not by the script under test: sorted by name, two spaces.
    (directory / BINARY).write_text(
        "".join(f"{sha256(executables[n])}  {n}\n" for n in sorted(EXECUTABLES)))
    (directory / (NPM + ".sha256")).write_text(checksum(NPM))


def fixture(directory, prefix):
    directory.mkdir()
    executables = {name: f"{prefix}:{name}\n".encode() for name in EXECUTABLES}
    for native, name in zip(NATIVES, EXECUTABLES):
        release_archive(directory / native, executables[name])
    (directory / NPM).write_bytes(f"{prefix}:{NPM}\n".encode())
    write_manifests(directory, executables)
    return executables


def run_payload(*args):
    return subprocess.run([sys.executable, str(SCRIPTS / "release-payload.py"), *map(str, args)],
                          capture_output=True, text=True, check=False)


class Payload(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory(prefix="release-payload-test-")
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)
        self.original = self.root / "original"
        self.rebuilt = self.root / "rebuilt"
        self.executables = fixture(self.original, "original-signed")
        fixture(self.rebuilt, "recompiled-different")
        self.output = self.root / "selected"

    def select(self, event):
        return run_payload("select", event, TAG, self.rebuilt, self.rebuilt, self.original,
                           self.output)

    def assert_refused(self, result, message):
        self.assertEqual(result.returncode, 73, result.stderr)
        self.assertIn("release payload: REFUSED", result.stderr)
        self.assertIn(message, result.stderr)
        self.assertFalse(self.output.exists())

    def test_replay_uses_original_native_manifest_npm_and_sidecar_bytes(self):
        result = self.select("workflow_dispatch")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(sorted(p.name for p in self.output.iterdir()), sorted(NAMES))
        for name in NAMES:
            self.assertEqual((self.output / name).read_bytes(), (self.original / name).read_bytes())
            self.assertNotEqual((self.output / name).read_bytes(), (self.rebuilt / name).read_bytes())

    def test_push_preserves_generated_bytes_and_ignores_replay_sources(self):
        for path in self.original.iterdir():
            path.write_text("untrusted replay input")
        result = self.select("push")
        self.assertEqual(result.returncode, 0, result.stderr)
        for name in NAMES:
            self.assertEqual((self.output / name).read_bytes(), (self.rebuilt / name).read_bytes())

    def test_replay_never_falls_back_to_rebuilt_bytes_for_each_missing_asset(self):
        for name in NAMES:
            with self.subTest(name=name):
                path = self.original / name
                content = path.read_bytes()
                path.unlink()
                result = self.select("workflow_dispatch")
                self.assertNotEqual(result.returncode, 0)
                self.assertFalse(self.output.exists())
                path.write_bytes(content)

    def test_tampered_native_or_npm_bytes_are_refused(self):
        for name in [*NATIVES, NPM]:
            with self.subTest(name=name):
                path = self.original / name
                content = path.read_bytes()
                path.write_text("replacement")
                result = self.select("workflow_dispatch")
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("checksum mismatch", result.stderr)
                self.assertFalse(self.output.exists())
                path.write_bytes(content)

    def test_manifest_cannot_omit_duplicate_or_escape_a_payload_name(self):
        path = self.original / "SHA256SUMS"
        good = path.read_text()
        for bad in ("", good.splitlines()[0] + "\n", good + good.splitlines()[0] + "\n",
                    good.replace(NATIVES[0], "../" + NATIVES[0])):
            with self.subTest(manifest=bad):
                path.write_text(bad)
                self.assertNotEqual(self.select("workflow_dispatch").returncode, 0)
                self.assertFalse(self.output.exists())
        path.write_text(good)
        (self.original / (NPM + ".sha256")).write_text(good)
        self.assertNotEqual(self.select("workflow_dispatch").returncode, 0)
        self.assertFalse(self.output.exists())

    def test_existing_output_and_symlink_input_are_refused(self):
        self.output.mkdir()
        (self.output / "evidence").write_text("retained")
        self.assertNotEqual(self.select("workflow_dispatch").returncode, 0)
        self.assertEqual((self.output / "evidence").read_text(), "retained")
        (self.output / "evidence").unlink()
        self.output.rmdir()
        (self.original / NATIVES[0]).unlink()
        (self.original / NATIVES[0]).symlink_to(self.rebuilt / NATIVES[0])
        self.assertNotEqual(self.select("workflow_dispatch").returncode, 0)
        self.assertFalse(self.output.exists())

    def test_unknown_event_never_selects_a_default(self):
        self.assertNotEqual(self.select("pull_request").returncode, 0)
        self.assertFalse(self.output.exists())

    def test_names_list_every_release_asset_once_npm_pair_last_in_the_payload(self):
        result = run_payload("names", TAG)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.splitlines(), [*NAMES, "multiple.intoto.jsonl"])
        self.assertEqual(result.stdout.splitlines()[-3:-1], [NPM, NPM + ".sha256"])
        self.assertNotEqual(run_payload("names", "9.9.9").returncode, 0)

    def test_attested_names_are_the_payload_without_the_npm_sidecar(self):
        result = run_payload("attested-names", TAG)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.splitlines(), NAMES[:-1])
        self.assertEqual(
            [name for name in result.stdout.splitlines() if name.endswith(".tar.gz")],
            NAMES[:4],
        )
        self.assertNotEqual(run_payload("attested-names", "9.9.9").returncode, 0)

    def test_binary_manifest_names_the_executable_each_archive_installs(self):
        result = run_payload("binary-manifest", TAG, self.original)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout, (self.original / BINARY).read_text())
        lines = result.stdout.splitlines()
        self.assertEqual([line.split("  ")[1] for line in lines], sorted(EXECUTABLES))
        for line in lines:
            digest, name = line.split("  ")
            self.assertEqual(digest, sha256(self.executables[name]))
        self.assertEqual(run_payload("check-binaries", TAG, self.original).returncode, 0)

    def test_altered_or_incomplete_binary_manifest_is_refused(self):
        path = self.original / BINARY
        good = path.read_text()
        first, *rest = good.splitlines(keepends=True)
        other = sha256(b"another executable")
        differs = "BINARY-SHA256SUMS differs from the archives' executables"
        for case, bad, message in (
                ("empty", "", "empty or non-regular payload: BINARY-SHA256SUMS"),
                ("missing line", "".join(rest), differs),
                ("extra line", good + f"{other}  nika-extra/nika\n", differs),
                ("duplicate line", good + first, differs),
                ("reordered", "".join([*rest, first]), differs),
                ("wrong digest", other + first[64:] + "".join(rest), differs),
                ("escaped name", good.replace("  nika-", "  ../nika-", 1), differs),
                ("one space", good.replace("  ", " ", 1), differs),
                ("CRLF line endings", good.replace("\n", "\r\n"), differs),
                ("CR line endings", good.replace("\n", "\r"), differs)):
            with self.subTest(case=case):
                # Bytes, so the file holds exactly the line endings of the case.
                path.write_bytes(bad.encode())
                self.assert_refused(self.select("workflow_dispatch"), message)
                self.assertEqual(run_payload("check-binaries", TAG, self.original).returncode, 73)
        path.write_text(good)
        self.assertEqual(self.select("workflow_dispatch").returncode, 0)

    def test_archive_without_exactly_one_regular_executable_is_refused(self):
        native = self.original / NATIVES[0]
        good = native.read_bytes()
        executable = self.executables[EXECUTABLES[0]]
        for case, members in (
                ("nested", [("bin/nika", executable, tarfile.REGTYPE)]),
                ("symlink", [("nika", b"/usr/bin/true", tarfile.SYMTYPE)]),
                ("directory", [("nika", b"", tarfile.DIRTYPE)]),
                ("twice", [("nika", executable, tarfile.REGTYPE),
                           ("nika", b"shadow", tarfile.REGTYPE)]),
                ("dot-slash alone", [("./nika", executable, tarfile.REGTYPE)]),
                ("dot-slash twin", [("nika", executable, tarfile.REGTYPE),
                                    ("./nika", b"shadow", tarfile.REGTYPE)]),
                ("rooted twin", [("nika", executable, tarfile.REGTYPE),
                                 ("/nika", b"shadow", tarfile.REGTYPE)]),
                ("dot-dot twin", [("nika", executable, tarfile.REGTYPE),
                                  ("completions/../nika", b"shadow", tarfile.REGTYPE)])):
            with self.subTest(case=case):
                archive(native, members)
                # Keep SHA256SUMS true to the bytes: the executable check alone refuses.
                write_manifests(self.original, self.executables)
                self.assert_refused(self.select("workflow_dispatch"),
                                    "expected one regular nika executable in " + NATIVES[0])
        native.write_bytes(b"not a gzip tarball")
        write_manifests(self.original, self.executables)
        self.assert_refused(self.select("workflow_dispatch"), "unreadable archive " + NATIVES[0])
        native.write_bytes(good)
        write_manifests(self.original, self.executables)
        self.assertEqual(self.select("workflow_dispatch").returncode, 0)

    def test_inventory_refuses_a_release_published_without_the_executable_manifest(self):
        inventory = self.root / "inventory"

        def rows(names):
            return "".join(f"{i}\t{n}\n" for i, n in enumerate(names, 100))
        inventory.write_text(rows(LEGACY_NAMES))
        result = run_payload("inventory", TAG, inventory)
        self.assertEqual(result.returncode, 73, result.stderr)
        self.assertIn("missing or extra original release assets", result.stderr)
        inventory.write_text(rows([*NAMES, "multiple.intoto.jsonl"]))
        result = run_payload("inventory", TAG, inventory)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(len(result.stdout.splitlines()), len(NAMES) + 1)


class Download(unittest.TestCase):
    def setUp(self):
        Payload.setUp(self)
        self.bin = self.root / "bin"
        self.bin.mkdir()
        (self.original / "multiple.intoto.jsonl").write_text("existing-statement")
        git = self.bin / "git"
        git.write_text('#!/bin/sh\n[ "$1" = ls-remote ] || exit 90\n'
                       f"printf '%s\\trefs/tags/{TAG}\\n' {SHA}\n")
        gh = self.bin / "gh"
        gh.write_text('''#!/usr/bin/env python3
import os, sys
from pathlib import Path
root = Path(os.environ['FIXTURE_ROOT'])
case = os.environ.get('FIXTURE_CASE', 'ok')
args = sys.argv[1:]
with (root / 'calls').open('a') as log:
    log.write(' '.join(args) + '\\n')
if args[0] != 'api' or '--method' in args:
    sys.exit(90)
endpoint = args[1]
if case == 'forbidden':
    sys.exit(1)
if endpoint == 'repos/example/nika/releases/123':
    count = (root / 'calls').read_text().count(endpoint + ' --jq')
    tag = 'v8.8.8' if case == 'state-drift' and count > 1 else 'v9.9.9'
    print('123\\t' + tag + '\\ttrue\\tfalse')
elif endpoint == 'repos/example/nika/releases/123/assets':
    assert '--paginate' in args
    count = (root / 'calls').read_text().count(endpoint + ' --paginate')
    for i, path in enumerate(sorted((root / 'original').iterdir()), 100):
        if case == 'missing' and i == 100:
            continue
        asset_id = i + 1000 if case == 'id-drift' and count > 1 else i
        print(str(asset_id) + '\\t' + path.name)
        if case == 'duplicate' and i == 100:
            print(str(asset_id + 1000) + '\\t' + path.name)
        if case == 'duplicate-id' and i == 100:
            print(str(asset_id) + '\\textra')
elif endpoint.startswith('repos/example/nika/releases/assets/'):
    assert 'Accept: application/octet-stream' in args
    index = int(endpoint.rsplit('/', 1)[1]) - 100
    path = sorted((root / 'original').iterdir())[index]
    sys.stdout.buffer.write(b'tampered' if case == 'tampered' else path.read_bytes())
    if case == 'partial':
        sys.exit(1)
else:
    sys.exit(90)
''')
        for script in (git, gh):
            script.chmod(0o755)
        self.env = {**os.environ, "PATH": str(self.bin) + os.pathsep + os.environ["PATH"],
                    "FIXTURE_ROOT": str(self.root), "GH_TOKEN": "synthetic-fixture"}

    def download(self, case="ok"):
        return subprocess.run(["bash", str(SCRIPTS / "read-release-payload.sh"),
                               "example/nika", "123", TAG, SHA, str(self.output)],
                              env={**self.env, "FIXTURE_CASE": case},
                              capture_output=True, text=True, check=False, timeout=15)

    def test_download_pins_exact_asset_ids_and_preserves_original_bytes(self):
        result = self.download()
        self.assertEqual(result.returncode, 0, result.stderr)
        for name in NAMES:
            self.assertEqual((self.output / name).read_bytes(), (self.original / name).read_bytes())
        calls = (self.root / "calls").read_text()
        self.assertEqual(calls.count("Accept: application/octet-stream"), len(NAMES))
        self.assertNotIn("releases/tags/", calls)
        self.assertNotIn("--method", calls)

    def test_missing_changed_duplicate_partial_and_tampered_assets_refuse(self):
        for case in ("forbidden", "missing", "duplicate", "duplicate-id", "id-drift",
                     "state-drift", "partial", "tampered"):
            with self.subTest(case=case):
                (self.root / "calls").write_text("")
                result = self.download(case)
                self.assertNotEqual(result.returncode, 0, result.stderr)
                self.assertFalse(self.output.exists())

    def test_existing_download_output_is_never_overwritten(self):
        self.output.mkdir()
        (self.output / "evidence").write_text("original")
        self.assertNotEqual(self.download().returncode, 0)
        self.assertEqual((self.output / "evidence").read_text(), "original")
        self.assertFalse((self.root / "calls").exists())


if __name__ == "__main__":
    unittest.main()
