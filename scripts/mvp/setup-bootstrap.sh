#!/usr/bin/env bash
# Provision an MVP installation through the real setup manifest, never via SQL.
set -euo pipefail
umask 077
exec python3 - "$@" <<'PYTHON'
import argparse
import json
import os
from pathlib import Path
import secrets
import stat
import subprocess
import tempfile

parser = argparse.ArgumentParser(description="Activate an ImpKeeper setup manifest without provisioning a provider route.")
for option in ("bin", "db", "audit-db", "token-file", "project-root"):
    parser.add_argument(f"--{option}", type=Path, required=True)
parser.add_argument("--project", required=True)
for option in ("vault-file", "passphrase-file", "route-file", "manifest"):
    parser.add_argument(f"--{option}", type=Path)
parser.add_argument("--project-name")
parser.add_argument("--profile-name", default="Helper")
parser.add_argument("--deployment-mode", choices=("headless", "local"), default="headless")
parser.add_argument("--create-passphrase", action="store_true", help="create a random passphrase for a fresh fixture")
parser.add_argument("--dry-run", action="store_true", help="validate without persisting a manifest or changing the installation")
args = parser.parse_args()


def fail(message):
    parser.exit(1, f"FAIL setup-bootstrap: {message}\n")


def private_parent(path):
    metadata = path.parent.stat()
    if metadata.st_uid != os.getuid() or metadata.st_mode & 0o022:
        fail("manifest and passphrase must be in trusted directories")


def create_private(path, data):
    private_parent(path)
    with os.fdopen(os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "wb") as handle:
        handle.write(data)


def write_manifest(path, data):
    try:
        create_private(path, data)
    except FileExistsError:
        # Allow byte-identical resume only; never replace existing material or follow a link.
        with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as handle:
            meta = os.fstat(handle.fileno())
            if (not stat.S_ISREG(meta.st_mode) or meta.st_uid != os.getuid()
                    or meta.st_nlink != 1 or meta.st_mode & 0o077
                    or handle.read(len(data) + 1) != data):
                fail("existing manifest differs or is not a private regular file")


try:
    if not os.access(args.bin, os.X_OK) or not args.bin.is_file():
        fail("--bin must name an executable impkeeper binary")
    if not args.project_root.is_dir():
        fail("project root must be an existing directory")
    vault, passphrase = args.vault_file, args.passphrase_file
    if args.route_file:
        with args.route_file.open() as handle:
            route = json.load(handle)
        vault = vault or Path(route["vault_file"])
        passphrase = passphrase or Path(route["vault_passphrase_file"])
    if vault is None or passphrase is None:
        fail("pass --vault-file and --passphrase-file, or --route-file")
    manifest = args.manifest or args.db.with_name("setup.toml")
    root = args.project_root.resolve()
    stores = [args.db, args.audit_db, args.token_file, vault, passphrase, manifest]
    stores.extend(Path(f"{db}{suffix}") for db in (args.db, args.audit_db) for suffix in ("-wal", "-shm", "-journal"))
    if args.route_file:
        stores.append(args.route_file)
    resolved = [path.resolve() for path in stores]
    if len(set(resolved)) != len(resolved) or any(root in (path, *path.parents) for path in resolved):
        fail("installation files must be distinct and outside the project root")
    if not passphrase.exists():
        if args.dry_run or not args.create_passphrase:
            fail("provide an existing passphrase file (dry-run never creates one)")
        create_private(passphrase, (secrets.token_hex(32) + "\n").encode())

    def quote(value):
        return json.dumps(str(value), ensure_ascii=False)

    data = f'''version = 1
    deployment_mode = {quote(args.deployment_mode)}
    activate = true

    [owner_authentication]
    enrollment_token_file = {quote(args.token_file.absolute())}

    [vault]
    file = {quote(vault.absolute())}
    passphrase_file = {quote(passphrase.absolute())}
    unlock_mode = "manual"

    [[agent_profiles]]
    name = {quote(args.profile_name)}
    slug = "helper"

    [[projects]]
    name = {quote(args.project_name or args.project)}
    slug = {quote(args.project)}
    root = {quote(args.project_root.absolute())}
    policy_preset = "standard"
    agent_profile = "helper"
    '''.encode()
    command = [str(args.bin.absolute()), "setup", "--db", str(args.db), "--audit-db", str(args.audit_db)]
    if args.dry_run:
        with tempfile.TemporaryFile() as preview:
            preview.write(data)
            preview.flush()
            preview.seek(0)
            # Paths in the manifest are absolute, so the preview needs no custom base directory.
            result = subprocess.run(command + ["--manifest", f"/proc/self/fd/{preview.fileno()}", "--dry-run"],
                                    pass_fds=(preview.fileno(),), check=False)
    else:
        write_manifest(manifest, data)
        result = subprocess.run(command + ["--manifest", str(manifest)], check=False)
    raise SystemExit(result.returncode)
except (OSError, ValueError, TypeError, KeyError) as error:
    fail(f"invalid bootstrap paths or route ({type(error).__name__})")
PYTHON
