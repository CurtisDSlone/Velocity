#!/usr/bin/env python3
"""Builds the Linux x86_64 `cargo-velocity` of a release, in an archive with its checksum beside it.

    python3 .github/linux_binary.py <version tag> <directory for the two files>

It needs docker, cargo and the network. The build runs in AlmaLinux 8, whose glibc is 2.28, since a
program runs on its own glibc and newer ones. It is not linked statically: musl's allocator made
`cargo velocity find` eight times slower. The archive carries the licences of what is compiled in.
"""
import hashlib
import json
import os
import re
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TARGET = "x86_64-unknown-linux-gnu"
OLDEST_GLIBC = (2, 28)

# The source is read-only to it, and what it leaves in /out belongs to who ran this.
BUILD = f"""
dnf -qy install gcc binutils
curl --proto =https -fsSL https://sh.rustup.rs | sh -s -- -qy --profile minimal
. ~/.cargo/env
CARGO_PROFILE_RELEASE_STRIP=symbols cargo build --release --locked -p cargo-velocity --target {TARGET} --target-dir /build
cp /build/{TARGET}/release/cargo-velocity /out/
cp "$(rustc --print sysroot)/share/doc/rust/COPYRIGHT-library.html" /out/RUST-STANDARD-LIBRARY.html
objdump -T /out/cargo-velocity > /out/symbols
chown {os.getuid()}:{os.getgid()} /out/*
"""


def run(*command):
    return subprocess.run(command, cwd=ROOT, check=True, stdout=subprocess.PIPE, text=True).stdout


def licences():
    """The licence files of every crate that is compiled in, one after the other."""
    tree = run("cargo", "tree", "--locked", "-p", "cargo-velocity", "-e", "normal", "--target", TARGET,
               "--prefix", "none", "--no-dedupe", "--format", "{p}")
    used = {tuple(line.split()[:2]) for line in tree.splitlines() if line}
    packages = json.loads(run("cargo", "metadata", "--locked", "--format-version", "1"))["packages"]
    parts = []
    for package in sorted(packages, key=lambda p: (p["name"], p["version"])):
        if (package["name"], "v" + package["version"]) not in used or package["source"] is None:
            continue
        files = sorted(f for f in Path(package["manifest_path"]).parent.iterdir()
                       if f.is_file() and re.match(r"(?i)(licen[cs]e|copying|copyright|notice|unlicense)", f.name))
        head = f"{package['name']} {package['version']}\n{package['license']}\n{package['repository']}\n"
        if not files:
            head += f"The crate holds no licence file. Its authors: {', '.join(package['authors']) or 'not named'}\n"
        parts.append("=" * 80 + "\n" + head + "".join(f"\n--- {f.name}\n{f.read_text(errors='replace')}" for f in files))
    return f"Crates compiled into cargo-velocity, {len(parts)} of them, with their licences.\n\n" + "\n".join(parts)


def main(tag, out):
    out.mkdir(parents=True, exist_ok=True)
    name = f"cargo-velocity-{tag}-x86_64-linux"
    with tempfile.TemporaryDirectory() as made:
        made = Path(made)
        subprocess.run(["docker", "run", "--rm", "-v", f"{ROOT}:/src:ro", "-v", f"{made}:/out", "-w", "/src",
                        "almalinux:8", "sh", "-euc", BUILD], check=True)
        needs = max(tuple(map(int, v.split("."))) for v in re.findall(r"GLIBC_([0-9.]+)", (made / "symbols").read_text()))
        if needs > OLDEST_GLIBC:
            sys.exit(f"the program needs glibc {needs}, newer than {OLDEST_GLIBC}")
        (made / "THIRD-PARTY.txt").write_text(licences())
        archive = out / f"{name}.tar.gz"
        with tarfile.open(archive, "w:gz") as tar:
            for file in (made / "cargo-velocity", ROOT / "LICENSE", made / "THIRD-PARTY.txt", made / "RUST-STANDARD-LIBRARY.html"):
                entry = tar.gettarinfo(file, f"{name}/{file.name}")
                entry.uid = entry.gid = 0
                entry.uname = entry.gname = ""
                entry.mode = 0o755 if file.name == "cargo-velocity" else 0o644
                with file.open("rb") as content:
                    tar.addfile(entry, content)
    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    (out / f"{archive.name}.sha256").write_text(f"{digest}  {archive.name}\n")
    print(f"{archive.name}: {archive.stat().st_size:,} bytes, needs glibc {'.'.join(map(str, needs))}\n{digest}")


if __name__ == "__main__":
    if len(sys.argv) != 3 or not re.fullmatch(r"v[0-9][0-9A-Za-z.+-]*", sys.argv[1]):
        sys.exit(__doc__)
    main(sys.argv[1], Path(sys.argv[2]).resolve())
