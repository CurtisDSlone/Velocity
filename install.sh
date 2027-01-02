#!/bin/sh
# Installs `cargo velocity` on Linux x86_64 from a release on GitHub: downloads the program, checks
# its checksum, and puts it in cargo's bin directory. It changes nothing else and needs no root.
#
#     sh install.sh            the latest release
#     sh install.sh v0.2.0     that one
#
# CARGO_HOME, when set, is where cargo's bin directory is looked for.
set -eu

repository=https://github.com/CurtisDSlone/Velocity

stop() {
    echo "install.sh: $1" >&2
    exit 1
}

# In a function, so a download of this script that was cut short runs nothing.
main() {
    system="$(uname -s) $(uname -m)"
    [ "$system" = "Linux x86_64" ] || stop "there is no built program for $system. With Rust installed, build it:
    cargo install --locked --git $repository cargo-velocity"
    for tool in curl tar gzip sha256sum; do
        command -v "$tool" >/dev/null || stop "$tool is needed and was not found"
    done

    version=${1:-}
    if [ -z "$version" ]; then
        # The page of the latest release redirects to the page of its tag.
        latest=$(curl --proto =https -fsSLI -o /dev/null -w '%{url_effective}' "$repository/releases/latest") ||
            stop "could not read $repository/releases/latest"
        version=${latest##*/}
        case $version in
            v[0-9]*) ;;
            *) stop "$repository has no release yet" ;;
        esac
    fi
    case $version in
        v[0-9]*) ;;
        [0-9]*) version=v$version ;;
        *) stop "$version is not a version: give one such as v0.2.0" ;;
    esac

    name=cargo-velocity-$version-x86_64-linux
    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    trap 'exit 1' HUP INT TERM
    for file in "$name.tar.gz" "$name.tar.gz.sha256"; do
        curl --proto =https -fsSL -o "$work/$file" "$repository/releases/download/$version/$file" ||
            stop "could not download $file of $version. The releases: $repository/releases"
    done
    (cd "$work" && sha256sum -c "$name.tar.gz.sha256" >/dev/null) ||
        stop "$name.tar.gz does not match its checksum. Nothing was installed"
    tar -xzf "$work/$name.tar.gz" -C "$work"

    # A system whose C library is too old cannot start it.
    said=$("$work/$name/cargo-velocity" --version 2>&1) || true
    case $said in
        "cargo-velocity ${version#v}") ;;
        "cargo-velocity "[0-9]*) stop "the archive of $version holds $said. Nothing was installed" ;;
        *) stop "the program does not run here: $said
It needs glibc 2.28 or later. With Rust installed, build it instead:
    cargo install --locked --git $repository --tag $version cargo-velocity" ;;
    esac

    bin=${CARGO_HOME:-$HOME/.cargo}/bin
    mkdir -p "$bin"
    # Copied beside the old one and then moved over it, so a running one is not written to.
    cp "$work/$name/cargo-velocity" "$bin/.cargo-velocity.new"
    chmod 755 "$bin/.cargo-velocity.new"
    mv -f "$bin/.cargo-velocity.new" "$bin/cargo-velocity"
    echo "installed cargo-velocity $version in $bin"

    command -v cargo >/dev/null ||
        echo "next: install Rust 1.92 or later, from https://rustup.rs. Velocity runs cargo and rustc"
    case :$PATH: in
        *":$bin:"*) ;;
        *) echo "next: add $bin to your PATH" ;;
    esac
    echo "next: cargo velocity new <name>"
}

main "$@"
