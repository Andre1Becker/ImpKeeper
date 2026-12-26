#!/usr/bin/env python3
"""Package the built web UI bundle into a reproducible tar.gz (ADR 0174).

Run from anywhere after `(cd ui && npm ci)`:

    python3 scripts/package-ui.py [--out DIR] [--no-build]

The archive holds `web/` (the directory for `impkeeper serve --api-ui-dir`),
the licence texts and `SHA256SUMS`. Equal inputs give equal bytes: entries are
sorted and carry no time, owner or host data. A `.sha256` file is written next
to the archive. The archive is not signed.
"""

import argparse
import gzip
import hashlib
import io
import json
import os
import re
import subprocess
import sys
import tarfile
import tomllib
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
UI = REPO / "ui"
BUNDLE = UI / "dist" / "web"


# Licence text required for every shipped package. Vite and Rolldown are build
# tools whose small runtime helpers end up in the bundle.
LICENCE_FILES = {
    "@fontsource-variable/geist": "geist-OFL-1.1.txt",
    "@fontsource-variable/geist-mono": "geist-mono-OFL-1.1.txt",
    "@phosphor-icons/web": "phosphor-icons-MIT.txt",
    "react": "react-MIT.txt",
    "react-dom": "react-MIT.txt",
    "scheduler": "react-MIT.txt",
    "vite": "vite-MIT.txt",
    "rolldown": "rolldown-MIT.txt",
}
INJECTED_BY_BUILD = ("vite", "rolldown")
# The file rules of `impkeeper serve` (crates/impkeeper-security/src/web_ui.rs).
SERVED_NAME = re.compile(r"[A-Za-z0-9_-][A-Za-z0-9._-]*")
SERVED_TYPES = {"html", "js", "css", "svg", "woff2", "woff", "ttf", "png", "ico"}


class PackageError(Exception):
    pass


def regular_files(root: Path) -> list[Path]:
    """All files below `root`; anything but files and directories is refused."""
    if root.is_symlink() or not root.is_dir():
        raise PackageError(f"not a directory: {root.relative_to(REPO)}")

    def fail(error: OSError) -> None:
        raise error

    files = []
    # Unlike `rglob`, this does not silently skip an unreadable directory.
    for directory, directories, names in os.walk(root, onerror=fail):
        for name in [*directories, *names]:
            path = Path(directory, name)
            if path.is_symlink() or not (path.is_file() or path.is_dir()):
                raise PackageError(f"not a regular file: {path.relative_to(REPO)}")
        files += [Path(directory, name) for name in names]
    return files


def collect() -> dict[str, bytes]:
    """Archive member name (without the top directory) to content."""
    if not (BUNDLE / "index.html").is_file():
        raise PackageError("ui/dist/web/index.html is missing; build the UI first")
    members = {}
    for path in regular_files(BUNDLE):
        relative = path.relative_to(BUNDLE)
        if (
            not all(SERVED_NAME.fullmatch(part) for part in relative.parts)
            or path.suffix[1:] not in SERVED_TYPES
        ):
            raise PackageError(f"the service would refuse: {relative.as_posix()}")
        members[f"web/{relative.as_posix()}"] = path.read_bytes()
    notices = (UI / "THIRD_PARTY_NOTICES.md").read_text(encoding="utf-8")
    lock = json.loads((UI / "package-lock.json").read_text(encoding="utf-8"))
    # Every non-development package (so transitive ones too) plus the build
    # tools that inject code.
    shipped = []
    for key, entry in lock["packages"].items():
        if "node_modules/" not in key or entry.get("link"):
            continue
        name = key.rsplit("node_modules/", 1)[1]
        if not entry.get("dev") or key.removeprefix("node_modules/") in INJECTED_BY_BUILD:
            shipped.append((name, entry["version"]))
    for name, version in shipped:
        row = [f"`{name}`", version]
        if not any(
            [cell.strip() for cell in line.split("|")[1:3]] == row
            for line in notices.splitlines()
        ):
            raise PackageError(f"no third-party notice for {name} {version}")
        licence = LICENCE_FILES.get(name)
        text = UI / "licenses" / licence if licence else None
        if text is None or not text.is_file() or not text.stat().st_size:
            raise PackageError(f"no licence text for {name}")
    members["LICENSE"] = (REPO / "LICENSE").read_bytes()
    members["THIRD_PARTY_NOTICES.md"] = notices.encode("utf-8")
    for path in regular_files(UI / "licenses"):
        members[f"licenses/{path.relative_to(UI / 'licenses').as_posix()}"] = (
            path.read_bytes()
        )
    sums = "".join(
        f"{hashlib.sha256(members[name]).hexdigest()}  {name}\n"
        for name in sorted(members)
    )
    members["SHA256SUMS"] = sums.encode("ascii")
    return members


def archive(top: str, members: dict[str, bytes]) -> bytes:
    directories = {top}
    for name in members:
        parts = name.split("/")[:-1]
        for depth in range(1, len(parts) + 1):
            directories.add("/".join([top, *parts[:depth]]))
    entries = [(name, None) for name in directories]
    entries += [(f"{top}/{name}", data) for name, data in members.items()]
    buffer = io.BytesIO()
    with (
        gzip.GzipFile(filename="", mode="wb", fileobj=buffer, mtime=0) as packed,
        tarfile.open(fileobj=packed, mode="w", format=tarfile.USTAR_FORMAT) as tar,
    ):
        for name, data in sorted(entries):
            info = tarfile.TarInfo(name)
            if data is None:
                info.type = tarfile.DIRTYPE
                info.mode = 0o755
                tar.addfile(info)
            else:
                info.mode = 0o644
                info.size = len(data)
                tar.addfile(info, io.BytesIO(data))
    return buffer.getvalue()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--out", type=Path, default=REPO / "target" / "package")
    parser.add_argument(
        "--no-build", action="store_true", help="package the existing ui/dist/web"
    )
    args = parser.parse_args()
    try:
        if not args.no_build:
            # The build's own output goes to stderr; stdout is the archive path.
            subprocess.run(
                ["npm", "run", "build"], cwd=UI, check=True, stdout=sys.stderr
            )
        cargo = tomllib.loads((REPO / "Cargo.toml").read_text(encoding="utf-8"))
        top = f"impkeeper-web-ui-{cargo['workspace']['package']['version']}"
        data = archive(top, collect())
        args.out.mkdir(parents=True, exist_ok=True)
        target = args.out / f"{top}.tar.gz"
        target.write_bytes(data)
        digest = hashlib.sha256(data).hexdigest()
        Path(f"{target}.sha256").write_text(
            f"{digest}  {target.name}\n", encoding="ascii"
        )
    except (OSError, PackageError, subprocess.CalledProcessError) as error:
        print(f"package-ui: {error}", file=sys.stderr)
        return 1
    print(target.resolve())
    return 0


if __name__ == "__main__":
    sys.exit(main())
