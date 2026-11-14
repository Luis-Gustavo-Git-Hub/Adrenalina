#!/usr/bin/env python3
"""Check the bundled Gamescope ELF requirements against runtime and host roots."""

from __future__ import annotations

import argparse
import re
import subprocess
import sys
from pathlib import Path

VERSION = re.compile(r"\b(GLIBCXX|GLIBC)_([0-9]+(?:\.[0-9]+)+)\b")


def version_tuple(value: str) -> tuple[int, ...]:
    return tuple(int(part) for part in value.split("."))


def parse_version_sections(output: str, section_type: str) -> dict[str, set[str]]:
    """Return GLIBC/GLIBCXX versions mentioned in ELF version sections."""
    found: dict[str, set[str]] = {"GLIBC": set(), "GLIBCXX": set()}
    section: str | None = None
    wanted = f"Version {section_type} section"
    for line in output.splitlines():
        if line.startswith("Version ") and " section" in line:
            section = section_type if line.startswith(wanted) else None
        if section != section_type:
            continue
        for family, version in VERSION.findall(line):
            found[family].add(version)
    return found


def readelf_versions(path: Path) -> tuple[dict[str, set[str]], dict[str, set[str]]]:
    result = subprocess.run(
        ["readelf", "--version-info", "--wide", str(path)],
        check=False,
        capture_output=True,
        text=True,
    )
    if result.returncode != 0:
        raise RuntimeError(f"readelf failed for {path}: {result.stderr.strip()}")
    return (
        parse_version_sections(result.stdout, "needs"),
        parse_version_sections(result.stdout, "definition"),
    )


def is_elf64(path: Path) -> bool:
    try:
        with path.open("rb") as stream:
            if stream.read(4) != b"\x7fELF":
                return False
            stream.seek(4)
            return stream.read(1) == b"\x02"
    except OSError:
        return False


def find_gamescope(root: Path) -> Path:
    matches = [path for path in root.rglob("gamescope-brokey") if is_elf64(path)]
    if not matches:
        raise RuntimeError(f"gamescope-brokey ELF64 not found under {root}")
    return matches[0]


def artifact_elfs(executable: Path) -> list[Path]:
    package = executable.parent.parent
    paths = [executable]
    for directory in (package / "lib", package / "bin"):
        if directory.is_dir():
            paths.extend(path for path in directory.rglob("*") if path.is_file() and is_elf64(path))
    return sorted(set(paths))


def provider_versions(root: Path, filename: str, family: str) -> set[str]:
    candidates = [
        path
        for directory in (
            root,
            root / "lib",
            root / "lib64",
            root / "lib/x86_64-linux-gnu",
            root / "usr/lib",
            root / "usr/lib64",
            root / "usr/lib/x86_64-linux-gnu",
        )
        for path in (directory / filename, *directory.glob(f"*/{filename}"))
        if path.is_file() and is_elf64(path)
    ]
    versions: set[str] = set()
    for path in candidates:
        _, definitions = readelf_versions(path)
        versions.update(definitions[family])
    return versions


def maximum(values: set[str]) -> str | None:
    return max(values, key=version_tuple) if values else None


def compare(required: set[str], available: set[str]) -> list[str]:
    if not available:
        return ["no version definitions found for target library"] if required else []
    highest = maximum(available)
    assert highest is not None
    max_tuple = version_tuple(highest)
    return sorted(
        (version for version in required if version_tuple(version) > max_tuple),
        key=version_tuple,
    )


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--artifact-root", type=Path, required=True)
    parser.add_argument("--runtime-root", type=Path, required=True)
    parser.add_argument("--host-root", type=Path, required=True)
    args = parser.parse_args()

    executable = find_gamescope(args.artifact_root)
    elfs = artifact_elfs(executable)
    requirements = {"GLIBC": set(), "GLIBCXX": set()}
    for path in elfs:
        needs, _ = readelf_versions(path)
        for family in requirements:
            requirements[family].update(needs[family])

    runtime_glibc = provider_versions(args.runtime_root, "libc.so.6", "GLIBC")
    host_glibc = provider_versions(args.host_root, "libc.so.6", "GLIBC")
    runtime_cxx = provider_versions(args.runtime_root, "libstdc++.so.6", "GLIBCXX")
    host_cxx = provider_versions(args.host_root, "libstdc++.so.6", "GLIBCXX")
    bundled_cxx = provider_versions(executable.parent.parent / "lib", "libstdc++.so.6", "GLIBCXX")

    print(f"Gamescope: {executable}")
    print(f"ELF64 files checked: {len(elfs)}")
    print(f"Highest GLIBC required: {maximum(requirements['GLIBC']) or 'none'}")
    print(f"Highest GLIBCXX required: {maximum(requirements['GLIBCXX']) or 'none'}")
    print(f"Runtime GLIBC provided: {maximum(runtime_glibc) or 'not found'}")
    print(f"Host GLIBC provided: {maximum(host_glibc) or 'not found'}")
    print(f"Runtime GLIBCXX provided: {maximum(runtime_cxx) or 'not found'}")
    print(f"Host GLIBCXX provided: {maximum(host_cxx) or 'not found'}")
    print(f"Bundled GLIBCXX provided: {maximum(bundled_cxx) or 'not found'}")

    errors: list[str] = []
    for label, provided in (("Freedesktop 26.08", runtime_glibc), ("host baseline", host_glibc)):
        for version in compare(requirements["GLIBC"], provided):
            errors.append(f"{label} does not provide {version}")
    effective_cxx = bundled_cxx or runtime_cxx
    for label, provided in (("Freedesktop 26.08", effective_cxx), ("host baseline", bundled_cxx or host_cxx)):
        for version in compare(requirements["GLIBCXX"], provided):
            errors.append(f"{label} does not provide {version}")

    if errors:
        print("ABI check failed:", file=sys.stderr)
        for error in errors:
            print(f"- {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
