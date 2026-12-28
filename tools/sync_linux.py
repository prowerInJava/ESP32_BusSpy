#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Mirror this worktree to the Linux build/flash workstation over SFTP.

The workstation has no rsync on the Windows side, so this tool walks the
local tree and uploads new/changed files, optionally deleting remote files
that no longer exist locally. It never touches anything outside
``remote_root``.

Configuration is read from (highest priority first):

1. command-line flags
2. ``$BUSSPY_SYNC_CONFIG`` (JSON file)
3. ``~/.busspy_sync.json``

Example ``~/.busspy_sync.json`` (keep it out of the repository)::

    {
      "host": "<workstation-host>",
      "port": 22,
      "username": "<user>",
      "key_filename": "~/.ssh/id_ed25519",
      "password": "<optional fallback>",
      "remote_root": "projects/ESP32_BusSpy"
    }

``remote_root`` is interpreted by the SFTP server. On the target account SFTP
is rooted at the login home, so a relative path such as
``projects/ESP32_BusSpy`` is the portable form; an absolute
``/home/<user>/...`` value is converted to the equivalent relative path.

Usage::

    python tools/sync_linux.py              # incremental upload
    python tools/sync_linux.py --dry-run    # show what would change
    python tools/sync_linux.py --delete     # mirror, removing stale remote files
    python tools/sync_linux.py --init       # create remote_root and sync
"""

from __future__ import annotations

import argparse
import json
import os
import posixpath
import sys
import time
from pathlib import Path

try:
    import paramiko
except ImportError:  # pragma: no cover - optional tooling dependency
    sys.exit("paramiko is required: pip install paramiko")

REPO_ROOT = Path(__file__).resolve().parent.parent

DEFAULT_CONFIG = {
    "host": "",
    "port": 22,
    "username": "",
    "key_filename": "~/.ssh/id_ed25519",
    "password": None,
    "remote_root": "projects/ESP32_BusSpy",
}

# Directories that never belong on the Linux build machine.
SKIP_DIRS = {
    ".git",
    "__pycache__",
    ".idea",
    ".venv",
    "venv",
    "myenv",
    ".myenv",
    "build",
    "build-idf",
    "managed_components",
    "log",
    "release",
    "dist",
    "dist-win",
    "build-win",
    "target",  # Rust 构建产物（数 GB），Linux 端用不到
    "node_modules",
    "dbcache",  # 解析缓存按本机绝对路径做键，换台机器就是废数据
}

# Large/irrelevant files.
SKIP_SUFFIXES = {".pyc", ".pyo", ".asc", ".spec"}
SKIP_RELATIVE_PREFIXES = (
    "demo/backup/",  # original 16 MB flash dump; not needed to build
)


def load_config(args) -> dict:
    cfg = dict(DEFAULT_CONFIG)
    path = os.environ.get("BUSSPY_SYNC_CONFIG") or os.path.expanduser("~/.busspy_sync.json")
    p = Path(os.path.expanduser(path))
    if p.is_file():
        cfg.update(json.loads(p.read_text(encoding="utf-8")))
    for key in ("host", "username", "password", "remote_root", "key_filename"):
        value = getattr(args, key, None)
        if value is not None:
            cfg[key] = value
    if args.port is not None:
        cfg["port"] = args.port
    return cfg


def normalize_remote_root(cfg: dict) -> str:
    """Return a path the SFTP server can open.

    The target SFTP server is rooted at the login home: absolute
    ``/home/<user>/...`` paths fail with ENOENT. Strip that prefix.
    """
    root = cfg["remote_root"].replace("\\", "/").strip("/")
    absolute_home = f"home/{cfg['username']}/"
    if root.startswith(absolute_home):
        root = root[len(absolute_home):]
    return root


def local_files(root: Path):
    """Yield (relative_posix_path, absolute Path) for every file to sync."""
    for dirpath, dirnames, filenames in os.walk(root):
        rel_dir = Path(dirpath).relative_to(root).as_posix()
        dirnames[:] = sorted(
            d for d in dirnames
            if d not in SKIP_DIRS and not (rel_dir + "/").startswith("log/")
        )
        for name in sorted(filenames):
            rel = name if rel_dir == "." else f"{rel_dir}/{name}"
            if rel.startswith(SKIP_RELATIVE_PREFIXES):
                continue
            if Path(name).suffix in SKIP_SUFFIXES:
                continue
            yield rel, Path(dirpath) / name


def remote_makedirs(sftp, path: str):
    """mkdir -p for an SFTP path relative to the login home."""
    parts = [p for p in path.split("/") if p]
    cur = ""
    for part in parts:
        cur = f"{cur}/{part}" if cur else part
        try:
            sftp.stat(cur)
        except IOError:
            sftp.mkdir(cur)


def remote_list(sftp, root: str):
    """Return every remote file path under root (posix, relative to root)."""
    found = []

    def walk(rel):
        base = posixpath.join(root, rel) if rel else root
        for attr in sftp.listdir_attr(base):
            child = posixpath.join(rel, attr.filename) if rel else attr.filename
            if attr.st_mode & 0o040000:  # directory
                walk(child)
            else:
                found.append(child)

    walk("")
    return found


def needs_upload(sftp, remote_path: str, local: Path) -> bool:
    try:
        st = sftp.stat(remote_path)
    except IOError:
        return True
    if st.st_size != local.stat().st_size:
        return True
    return local.stat().st_mtime > st.st_mtime + 1.0


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--host")
    ap.add_argument("--port", type=int)
    ap.add_argument("--username")
    ap.add_argument("--password")
    ap.add_argument("--key-filename")
    ap.add_argument("--remote-root", help="SFTP path, relative to the login home")
    ap.add_argument("--delete", action="store_true", help="remove remote files absent locally")
    ap.add_argument("--dry-run", action="store_true")
    ap.add_argument("--init", action="store_true", help="create remote_root before syncing")
    ap.add_argument("--verbose", action="store_true")
    args = ap.parse_args()

    cfg = load_config(args)
    if not cfg.get("host") or not cfg.get("username"):
        sys.exit(
            "sync target is not configured: create ~/.busspy_sync.json with "
            '{"host": "...", "username": "...", "remote_root": "..."} '
            "or pass --host/--username"
        )
    remote_root = normalize_remote_root(cfg)

    client = paramiko.SSHClient()
    client.set_missing_host_key_policy(paramiko.AutoAddPolicy())
    connect_kwargs = {
        "hostname": cfg["host"],
        "port": int(cfg["port"]),
        "username": cfg["username"],
        "timeout": 20,
        "banner_timeout": 20,
        "auth_timeout": 20,
    }
    key_filename = cfg.get("key_filename")
    if key_filename:
        connect_kwargs["key_filename"] = os.path.expanduser(key_filename)
    if cfg.get("password"):
        connect_kwargs["password"] = cfg["password"]
    client.connect(**connect_kwargs)
    sftp = client.open_sftp()

    try:
        if args.init or args.dry_run:
            print(f"remote root: {cfg['host']}:{remote_root}")
        if args.init and not args.dry_run:
            remote_makedirs(sftp, remote_root)

        uploaded = 0
        skipped = 0
        started = time.time()
        for rel, local_path in local_files(REPO_ROOT):
            remote_path = posixpath.join(remote_root, rel)
            if not needs_upload(sftp, remote_path, local_path):
                skipped += 1
                continue
            if args.verbose or args.dry_run:
                print(f"{'would upload' if args.dry_run else 'upload'} {rel}")
            if args.dry_run:
                uploaded += 1
                continue
            remote_makedirs(sftp, posixpath.dirname(remote_path))
            sftp.put(str(local_path), remote_path)
            # Preserve mtime so the next run can skip unchanged files.
            mtime = int(local_path.stat().st_mtime)
            sftp.utime(remote_path, (mtime, mtime))
            uploaded += 1

        deleted = 0
        if args.delete:
            local_set = {rel for rel, _ in local_files(REPO_ROOT)}
            for rel in remote_list(sftp, remote_root):
                if rel not in local_set:
                    if args.verbose or args.dry_run:
                        print(f"{'would delete' if args.dry_run else 'delete'} {rel}")
                    if not args.dry_run:
                        sftp.remove(posixpath.join(remote_root, rel))
                    deleted += 1

        elapsed = time.time() - started
        print(
            f"sync {'(dry-run) ' if args.dry_run else ''}done: "
            f"{uploaded} uploaded, {skipped} unchanged, {deleted} deleted "
            f"in {elapsed:.1f}s -> {cfg['host']}:{remote_root}"
        )
        return 0
    finally:
        sftp.close()
        client.close()


if __name__ == "__main__":
    raise SystemExit(main())
