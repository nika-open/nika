#!/usr/bin/env python3
"""Select exact release bytes; checksums are integrity, not signature proof.

The draft owner supplies replay bytes by asset ID. The read-only workflow job
must verify their existing attestations before exposing the selected artifact.

This file is the one source of the release asset names: the workflow and the
release scripts read them through the `names` subcommand.
"""

import argparse
import hashlib
from pathlib import Path
import posixpath
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import zlib

PLATFORMS = ("macos-arm64", "macos-x64", "linux-arm64", "linux-x64")
BINARY_MANIFEST = "BINARY-SHA256SUMS"


def native_names(tag):
    return [f"nika-{platform}-{tag[1:]}.tar.gz" for platform in PLATFORMS]


def binary_names(tag):
    """The manifest name of the executable each archive installs."""
    return [f"nika-{platform}-{tag[1:]}/nika" for platform in PLATFORMS]


def payload_names(tag):
    npm = f"nika-open-nika-check-wasm-{tag[1:]}.tgz"
    # The npm pair stays last: select() routes names[-2:] to the npm source.
    return [*native_names(tag), "SHA256SUMS", BINARY_MANIFEST, npm, npm + ".sha256"]


def release_names(tag):
    """Every asset of a published release: the payload and the SLSA statement."""
    return [*payload_names(tag), "multiple.intoto.jsonl"]


def attested_names(tag):
    """The release files that carry a GitHub build attestation of their own."""
    return [name for name in payload_names(tag) if not name.endswith(".sha256")]


def regular(path):
    if path.is_symlink() or not path.is_file() or path.stat().st_size == 0:
        raise ValueError(f"missing, empty or non-regular payload: {path.name}")
    return path


def verify_checksums(directory, manifest, expected):
    records = {}
    for line in regular(directory / manifest).read_text().splitlines():
        match = re.fullmatch(r"([0-9a-fA-F]{64}) [ *]([^/\\]+)", line)
        if not match or match[2] in records:
            raise ValueError(f"malformed or duplicate checksum in {manifest}")
        records[match[2]] = match[1].lower()
    if set(records) != set(expected):
        raise ValueError(f"checksum names differ from the exact payload in {manifest}")
    for name, digest in records.items():
        with regular(directory / name).open("rb") as source:
            actual = hashlib.file_digest(source, "sha256").hexdigest()
        if actual != digest:
            raise ValueError(f"checksum mismatch: {name}")


def installs_nika(member):
    """Whether a member extracts to `nika` at the root, however it spells the path."""
    return posixpath.normpath(member.name.lstrip("/")) == "nika"


def executable_digest(archive):
    """sha256 of the one regular `nika` member an archive installs, read in place."""
    try:
        with tarfile.open(regular(archive), "r:gz") as bundle:
            members = [m for m in bundle.getmembers() if installs_nika(m)]
            if len(members) != 1 or members[0].name != "nika" or not members[0].isreg():
                raise ValueError(f"expected one regular nika executable in {archive.name}")
            return hashlib.file_digest(bundle.extractfile(members[0]), "sha256").hexdigest()
    except (tarfile.TarError, EOFError, zlib.error) as error:
        raise ValueError(f"unreadable archive {archive.name}: {error}") from error


def binary_manifest(tag, directory):
    """`<sha256>  nika-<platform>-<version>/nika` lines, sorted by name."""
    lines = [f"{executable_digest(directory / archive)}  {name}\n"
             for archive, name in zip(native_names(tag), binary_names(tag))]
    return "".join(sorted(lines, key=lambda line: line.split("  ", 1)[1]))


def verify_binary_manifest(tag, directory):
    # Bytes, not text: a text read folds line endings before the comparison.
    expected = binary_manifest(tag, directory).encode()
    if regular(directory / BINARY_MANIFEST).read_bytes() != expected:
        raise ValueError(f"{BINARY_MANIFEST} differs from the archives' executables")


def validate(tag, directory):
    names = payload_names(tag)
    if directory.is_symlink() or not directory.is_dir():
        raise ValueError("payload directory is missing or symlinked")
    if {p.name for p in directory.iterdir()} != set(names):
        raise ValueError(f"expected exactly {len(names)} payload files")
    for name in names:
        regular(directory / name)
    verify_checksums(directory, "SHA256SUMS", native_names(tag))
    verify_binary_manifest(tag, directory)
    verify_checksums(directory, names[-1], [names[-2]])


def inventory(tag, path):
    """Pin every release asset name/ID, including the separate statement."""
    records = {}
    ids = set()
    for line in path.read_text().splitlines():
        parts = line.split("\t")
        if len(parts) != 2 or not re.fullmatch(r"[1-9][0-9]*", parts[0]):
            raise ValueError("malformed release asset inventory")
        asset_id, name = parts
        if name in records or asset_id in ids:
            raise ValueError("duplicate release asset identity")
        records[name] = asset_id
        ids.add(asset_id)
    if set(records) != set(release_names(tag)):
        raise ValueError("missing or extra original release assets; replay cannot rebuild them")
    for name in sorted(records):
        print(f"{records[name]}\t{name}")


def select(event, tag, native, npm, replay, output):
    if output.exists() or output.is_symlink():
        raise ValueError("payload output already exists")
    if event not in ("push", "workflow_dispatch"):
        raise ValueError(f"unsupported payload source event: {event}")
    names = payload_names(tag)
    # Copy without unpacking/repacking: archives, manifests and npm sidecars
    # retain their exact signed bytes. A replay NEVER consults rebuilt files.
    with tempfile.TemporaryDirectory(prefix="release-payload-", dir=output.parent) as tmp:
        staged = Path(tmp)
        for name in names:
            source = replay if event == "workflow_dispatch" else (
                npm if name in names[-2:] else native)
            shutil.copyfile(regular(source / name), staged / name)
        validate(tag, staged)
        # copytree reserves the destination with mkdir: an existing/raced path
        # is refused, never replaced, including an empty directory or symlink.
        shutil.copytree(staged, output)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("names", help="every release asset name, one per line").add_argument("tag")
    commands.add_parser(
        "attested-names", help="every build-attested release file name, one per line"
    ).add_argument("tag")
    for command in ("validate", "inventory", "binary-manifest", "check-binaries"):
        sub = commands.add_parser(command)
        sub.add_argument("tag")
        sub.add_argument("path", type=Path)
    sub = commands.add_parser("select")
    sub.add_argument("event")
    sub.add_argument("tag")
    for name in ("native", "npm", "replay", "output"):
        sub.add_argument(name, type=Path)
    args = parser.parse_args()
    subprocess.run(["bash", str(Path(__file__).with_name("check-release-tag.sh")), args.tag],
                   check=True)
    if args.command == "names":
        print("\n".join(release_names(args.tag)))
    elif args.command == "attested-names":
        print("\n".join(attested_names(args.tag)))
    elif args.command == "binary-manifest":
        sys.stdout.write(binary_manifest(args.tag, args.path))
    elif args.command == "check-binaries":
        verify_binary_manifest(args.tag, args.path)
    elif args.command == "select":
        select(args.event, args.tag, args.native, args.npm, args.replay, args.output)
    elif args.command == "validate":
        validate(args.tag, args.path)
    else:
        inventory(args.tag, args.path)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        print(f"release payload: REFUSED {error}", file=sys.stderr)
        sys.exit(73)
