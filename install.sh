#!/bin/sh
# Lilt installer for Linux and macOS. Run as your normal user.
set -eu

die() { printf 'Lilt: %s\n' "$*" >&2; exit 1; }
have() { command -v "$1" >/dev/null 2>&1; }
fetch() {
    curl --proto '=https' --proto-redir '=https' -fsSL --retry 3 --connect-timeout 15 -o "$2" "$1"
}
digest() {
    if have sha256sum; then sha256sum "$1"; else shasum -a 256 "$1"; fi | awk '{print $1}'
}
expected() {
    awk -v name="$2" '$2 == name || $2 == "*" name {print $1}' "$1"
}
verify() {
    [ "${#2}" -eq 64 ] && [ "$(digest "$1")" = "$2" ] || die "SHA-256 check failed for ${1##*/}. No unverified program was installed."
}
asset() {
    if [ -n "$source_dir" ]; then
        cp "$source_dir/$1" "$tmp/$1"
    else
        fetch "$base/$1" "$tmp/$1"
    fi
}
as_root() {
    if [ "$(id -u)" -eq 0 ]; then "$@"
    elif have sudo; then sudo "$@"
    elif have doas; then doas "$@"
    else die "Install $packages with your package manager, then rerun this script."
    fi
}
has_js() {
    if have node && node -e 'process.exit(parseInt(process.versions.node, 10) >= 22 ? 0 : 1)' 2>/dev/null; then
        return 0
    fi
    have deno && deno --version 2>/dev/null |
        awk -F '[ .]' '/^deno / && ($2 > 2 || ($2 == 2 && $3 >= 3)) {ok=1} END {exit !ok}'
}

linux_packages() {
    packages=
    have mpv || packages=mpv
    if ! have ffmpeg || ! have ffprobe; then
        ffmpeg=ffmpeg
        if have dnf && [ -f /etc/fedora-release ]; then ffmpeg="ffmpeg-free"; fi
        packages="$packages $ffmpeg"
    fi
    if [ "$mode" = full ] && ! has_js; then
        if [ "$libc" = musl ]; then
            packages="$packages nodejs"
        elif ! have unzip; then
            packages="$packages unzip"
        fi
    fi
    [ -n "$packages" ] || return 0
    printf 'Installing system packages: %s\n' "$packages"
    # Only package names from the fixed lists above are split.
    # shellcheck disable=SC2086
    set -- $packages
    if have apt-get; then
        as_root apt-get update
        as_root apt-get install -y --no-install-recommends "$@"
    elif have dnf; then as_root dnf install -y "$@"
    elif have pacman; then as_root pacman -S --needed --noconfirm "$@"
    elif have zypper; then as_root zypper --non-interactive install "$@"
    elif have apk; then as_root apk add "$@"
    else die "Install $packages with your package manager, then rerun the installer."
    fi
}

# Use official self-contained binaries. Older distro versions of
# yt-dlp often lack the JS challenge solver. Do not replace system commands.
online_tools() {
    mkdir -p "$tools"
    suffix=
    [ "$arch" = x64 ] || suffix=_aarch64
    ytdlp=yt-dlp_linux$suffix
    [ "$libc" = glibc ] || ytdlp=yt-dlp_musllinux$suffix
    [ "$os" != macos ] || ytdlp=yt-dlp_macos
    upstream=https://github.com/yt-dlp/yt-dlp/releases/latest/download
    printf 'Checking yt-dlp for YouTube…\n'
    fetch "$upstream/SHA2-256SUMS" "$tmp/yt.sums"
    hash=$(expected "$tmp/yt.sums" "$ytdlp")
    if [ ! -x "$tools/yt-dlp" ] || [ "$(digest "$tools/yt-dlp")" != "$hash" ]; then
        fetch "$upstream/$ytdlp" "$tmp/$ytdlp"
        verify "$tmp/$ytdlp" "$hash"
        put "$tmp/$ytdlp" "$tools/yt-dlp"
    fi
    if ! has_js; then
        [ "$libc" != musl ] || die 'Install Node.js 22 or newer for YouTube.'
        printf 'Installing Deno for yt-dlp…\n'
        zip=deno-$cpu-unknown-linux-gnu.zip
        [ "$os" != macos ] || zip=deno-$cpu-apple-darwin.zip
        upstream=https://github.com/denoland/deno/releases/latest/download
        fetch "$upstream/$zip.sha256sum" "$tmp/deno.sum"
        fetch "$upstream/$zip" "$tmp/$zip"
        verify "$tmp/$zip" "$(awk 'NR==1 {print $1}' "$tmp/deno.sum")"
        unzip -p "$tmp/$zip" deno > "$tmp/deno"
        put "$tmp/deno" "$tools/deno"
    fi
}

# Use the native mpv bundle on Intel Macs where Homebrew no longer
# supplies bottles. Keep the app's bundled libraries beside its executable.
mac_intel() {
    mkdir -p "$tools"
    if ! have mpv; then
        printf 'Installing mpv for Intel Macs…\n'
        fetch https://github.com/mpv-player/mpv/releases/download/v0.42.0/mpv-v0.42.0-macos-15-intel.zip "$tmp/mpv.zip"
        verify "$tmp/mpv.zip" 2d2f34350ff844b6014c35f21ca142937275e19c0c673150a8564fcd2f3bfa14
        unzip -p "$tmp/mpv.zip" mpv.tar.gz > "$tmp/mpv.tar.gz"
        tar -xzf "$tmp/mpv.tar.gz" -C "$tools"
        ln -sf mpv.app/Contents/MacOS/mpv "$tools/mpv"
    fi
    for tool in ffmpeg ffprobe; do
        if have "$tool"; then continue; fi
        printf 'Installing %s…\n' "$tool"
        case "$tool" in
            ffmpeg) hash=9962f7b3c01af9ac89673c91df9ef998343a280ac0857c295e2d2a301820598a ;;
            ffprobe) hash=fe81b028c213d6387a5c6b315692b3ceddcd31eb6dae55bbcae257a862573918 ;;
        esac
        fetch "https://evermeet.cx/ffmpeg/$tool-9.1.zip" "$tmp/$tool.zip"
        verify "$tmp/$tool.zip" "$hash"
        unzip -p "$tmp/$tool.zip" "$tool" > "$tmp/$tool"
        put "$tmp/$tool" "$tools/$tool"
    done
}

mac_packages() {
    if [ "$arch" = x64 ]; then mac_intel; return; fi
    if ! have brew && [ -x /opt/homebrew/bin/brew ]; then
        brew_path=/opt/homebrew/bin
        PATH=$brew_path:$PATH
    fi
    packages=
    have mpv || packages=mpv
    if ! have ffmpeg || ! have ffprobe; then packages="$packages ffmpeg"; fi
    [ -n "$packages" ] || return 0
    if ! have brew; then
        printf 'Starting the official Homebrew installer for %s…\n' "$packages"
        fetch https://raw.githubusercontent.com/Homebrew/install/HEAD/install.sh "$tmp/brew.sh"
        /bin/bash "$tmp/brew.sh" </dev/tty
        brew_path=/opt/homebrew/bin
        PATH=$brew_path:$PATH
    fi
    # shellcheck disable=SC2086
    brew install $packages
}

# Replace an executable only after it is fully written on the same filesystem.
put() {
    [ ! -d "$2" ] || die "A folder already exists at $2"
    stage=$(mktemp "$2.XXXXXXXX")
    cp "$1" "$stage"
    chmod 755 "$stage"
    mv -f "$stage" "$2"
    stage=
}
add_path() {
    entry="\$HOME/.local/bin"
    case ":$original_path:" in
        *":$bin:"*) [ -n "$brew_path" ] || return 0 ;;
    esac
    if [ -n "$brew_path" ]; then entry=$entry:$brew_path; fi
    line="export PATH=\"$entry:\$PATH\""
    case "${SHELL##*/}" in
        zsh) rc=${ZDOTDIR:-$HOME}/.zshrc ;;
        bash)
            rc=$HOME/.bashrc
            if [ "$os" = macos ]; then rc=$HOME/.bash_profile; fi ;;
        fish)
            rc=${XDG_CONFIG_HOME:-$HOME/.config}/fish/conf.d/lilt.fish
            line="fish_add_path \"\$HOME/.local/bin\""
            if [ -n "$brew_path" ]; then line="$line $brew_path"; fi ;;
        *) rc=$HOME/.profile ;;
    esac
    if ! grep -qFx "$line" "$rc" 2>/dev/null; then
        mkdir -p "${rc%/*}"
        printf '\n# Lilt\n%s\n' "$line" >> "$rc"
        printf 'Added the command to %s. Open a new terminal to use lilt.\n' "$rc"
    fi
}

main() {
    mode=full
    change_path=yes
    source_dir=
    base=https://github.com/sansnow/lilt/releases/latest/download
    while [ "$#" -gt 0 ]; do
        case "$1" in
            --no-deps) mode=none ;;
            --local-only) mode=local ;;
            --no-path) change_path=no ;;
            --from-dir) shift; source_dir=${1:?Provide a directory of release files} ;;
            --help|-h) echo "Usage: sh install.sh [--no-deps | --local-only] [--no-path] [--from-dir DIR]"; return ;;
            *) die "Unknown option $1. See --help." ;;
        esac
        shift
    done
    case "$(uname -s)" in
        Linux) os=linux ;;
        Darwin) os=macos ;;
        *) die 'Use install.ps1 for Windows. This script supports Linux and macOS.' ;;
    esac
    case "$(uname -m)" in
        x86_64|amd64) arch=x64; cpu=x86_64 ;;
        aarch64|arm64) arch=arm64; cpu=aarch64 ;;
        *) die "No desktop build for $(uname -m). See INSTALL.md for source builds." ;;
    esac
    if [ -z "$source_dir" ] || [ "$mode" != none ]; then have curl || die 'Install curl and rerun.'; fi
    have sha256sum || have shasum || die 'Install sha256sum or shasum first.'
    bin=$HOME/.local/bin
    tools=${XDG_DATA_HOME:-$HOME/.local/share}/lilt/tools
    if [ "$os" = macos ]; then tools="$HOME/Library/Application Support/lilt/tools"; fi
    original_path=$PATH
    brew_path=
    SHELL=${SHELL:-sh}
    tmp=$(mktemp -d "${TMPDIR:-/tmp}/lilt.XXXXXXXX")
    stage=
    trap 'rm -rf "$tmp"; if [ -n "$stage" ]; then rm -f "$stage"; fi' EXIT
    trap 'exit 1' HUP INT TERM
    archive=lilt-$os-$arch.tar.gz
    printf 'Getting Lilt for %s %s…\n' "$os" "$arch"
    asset SHA256SUMS
    asset "$archive"
    verify "$tmp/$archive" "$(expected "$tmp/SHA256SUMS" "$archive")"
    tar -xzf "$tmp/$archive" -C "$tmp" ./lilt
    [ -f "$tmp/lilt" ] && [ ! -L "$tmp/lilt" ] || die 'The archive has no executable.'
    mkdir -p "$bin"
    if [ "$mode" != none ]; then
        libc=glibc
        PATH=$tools:$PATH
        if [ "$os" = macos ]; then
            mac_packages
        else
            if ldd --version 2>&1 | grep -qi musl; then libc=musl; fi
            linux_packages
        fi
        if [ "$mode" = full ]; then online_tools; fi
    fi
    # Test from the destination filesystem, including on systems with noexec /tmp.
    stage=$(mktemp "$bin/.lilt.XXXXXXXX")
    cp "$tmp/lilt" "$stage"
    chmod 755 "$stage"
    if [ "$mode" = none ]; then "$stage" --version; else "$stage" --doctor; fi
    [ ! -d "$bin/lilt" ] || die "A folder already exists at $bin/lilt"
    mv -f "$stage" "$bin/lilt"
    stage=
    if [ "$change_path" = yes ]; then add_path; fi
    printf 'Installed %s. Start now with %s/lilt\n' "$bin/lilt" "$bin"
}
main "$@"
