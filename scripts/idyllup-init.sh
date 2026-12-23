#!/bin/sh
# Installs Idyll on macOS, Linux and Android (in Termux), from a release.
#
#   curl -fsSL https://raw.githubusercontent.com/idyll-org/Idyllup/main/scripts/idyllup-init.sh | sh
#
# All this does is download `idyllup` for this machine and run
# `idyllup install`. idyllup does the rest: it copies itself into
# ~/.idyll/bin, fetches the toolchain, and adds that directory to your PATH.
# It is the same program the Windows `.exe` is, and the one that later runs
# `idyllup update`. Like `rustup-init`, this installer is just the tool itself.
#
# Nothing is built. To build Idyll from source, use `scripts/install.sh` from
# a checkout of idyll-org/Idyll.
#
# Options go to `idyllup install`: with `sh -s -- <options>` after a pipe,
#
#   curl -fsSL …/idyllup-init.sh | sh -s -- --version v0.2.0
#
# `--bundle` installs every language and tool at once instead -- what
# `idyllup install bundle` installs -- and `--bundle nightly` their nightly
# builds. Run with --help for the list.
#
# The download is checked against the SHA256SUMS file of the same release
# before it is run: a file cut short, swapped or changed on the way stops the
# install, and nothing is run.
#
# `IDYLLUP_INIT_DIR`, where it is set, is a directory holding a release's
# files -- `idyllup-<target>` and `SHA256SUMS` -- to install from instead of
# downloading them: what CI sets to test this script on a build before it is
# released.
#
# Where `GITHUB_TOKEN` is set, as a CI job can set it to `${{ github.token }}`,
# the requests to GitHub carry it -- here and in idyllup -- and are held to
# that token's rate limit rather than to the one every unnamed request from
# the runner's address shares, which a busy CI provider's runners exhaust.

set -eu

REPO="idyll-org/Idyllup"
VERSION="latest"
PASS_THROUGH=""
# What `idyllup install` is told to install first: nothing for Idyll, or
# `bundle` and the channel after it.
WHAT=""

main() {
    parse_args "$@"
    # A bundle's channel and a release's tag both say which to install.
    case "$WHAT" in
        "bundle "*)
            [ "$VERSION" = "latest" ] \
                || err "--${WHAT} and --version $VERSION both say which release: give one of them"
            ;;
    esac

    target="$(detect_target)"
    asset="idyllup-$target"
    if [ "$VERSION" = "latest" ]; then
        url="https://github.com/$REPO/releases/latest/download/$asset"
    else
        url="https://github.com/$REPO/releases/download/$VERSION/$asset"
        PASS_THROUGH="--version $VERSION $PASS_THROUGH"
    fi

    tmp="$(mktemp -d)"
    # shellcheck disable=SC2064
    trap "rm -rf \"$tmp\"" EXIT

    if [ -n "${IDYLLUP_INIT_DIR:-}" ]; then
        say "taking idyllup for $target from $IDYLLUP_INIT_DIR"
        cp "$IDYLLUP_INIT_DIR/$asset" "$tmp/idyllup" \
            || err "$IDYLLUP_INIT_DIR holds no $asset"
        cp "$IDYLLUP_INIT_DIR/SHA256SUMS" "$tmp/SHA256SUMS" \
            || err "$IDYLLUP_INIT_DIR holds no SHA256SUMS"
    else
        say "downloading idyllup for $target"
        download "$url" "$tmp/idyllup" || err "could not download $url
       There may be no release build for $target, or no release $VERSION.
       To build Idyll from source instead, clone idyll-org/Idyll and
       run scripts/install.sh from it."
        download "${url%/*}/SHA256SUMS" "$tmp/SHA256SUMS" \
            || err "could not download the SHA256SUMS of the release, which the
       download is checked against: ${url%/*}/SHA256SUMS"
    fi
    verify "$tmp/idyllup" "$asset" "$tmp/SHA256SUMS"
    chmod 755 "$tmp/idyllup"

    # One that does not run at all -- cut short, built for another machine,
    # or in a temporary directory that may not run programs -- is said to be
    # that, before anything is asked of it.
    if ! "$tmp/idyllup" --version >/dev/null 2>&1; then
        err "the idyllup downloaded for $target does not run here.
       The download may be cut short or for another machine, or $tmp
       may be where programs are not allowed to run (mounted noexec):
       set TMPDIR to a directory where they are, and run this again."
    fi

    # An idyllup that did not know the bundle would read `install bundle` as
    # a release tagged `bundle`. Its help says whether it knows the bundle.
    case "$WHAT" in
        bundle*)
            if ! "$tmp/idyllup" help 2>/dev/null | grep -q 'install bundle'; then
                err "--bundle needs an idyllup that knows the bundle, and the idyllup
       of this release does not. Take a newer one: --version <tag> --bundle"
            fi
            ;;
    esac

    # Not `exec`: the trap has to run afterwards to remove the download, which
    # idyllup has already copied into place by then.
    # shellcheck disable=SC2086
    "$tmp/idyllup" install $WHAT $PASS_THROUGH
}

parse_args() {
    while [ $# -gt 0 ]; do
        case "$1" in
            --version)
                [ $# -ge 2 ] || err "--version needs a tag, e.g. --version v0.2.0"
                VERSION="$2"
                shift 2
                ;;
            --bundle)
                WHAT="bundle"
                # A channel may follow: `--bundle nightly`.
                case "${2:-}" in
                    stable|nightly) WHAT="bundle $2"; shift ;;
                esac
                shift
                ;;
            --no-modify-path) PASS_THROUGH="$PASS_THROUGH --no-modify-path"; shift ;;
            --force) PASS_THROUGH="$PASS_THROUGH --force"; shift ;;
            --help|-h) usage; exit 0 ;;
            *) err "unknown option: $1 (try --help)" ;;
        esac
    done
}

usage() {
    cat <<'EOF'
Downloads idyllup and runs `idyllup install`, which installs Idyll.

    idyllup-init.sh [options]

    --version <TAG>    a particular release, not the newest
    --bundle [CHANNEL] every language and tool at once: idyll and
                       idyll-fmt, each tool from its language's release,
                       and those not yet published passed over. CHANNEL
                       is stable (the default) or nightly. --version
                       names idyllup's own release, not the bundle's.
    --no-modify-path   do not touch your shell profiles
    --force            install again even if it is already here

Afterwards, idyllup manages the installation:

    idyllup update          bring the toolchain up to date
    idyllup show            what is installed, and where
    idyllup install nightly Idyll's nightly build
    idyllup install bundle  every language and tool at once
    idyllup tui             every tool, in a window
    idyllup uninstall

IDYLL_HOME overrides where everything goes. To build Idyll from source,
run scripts/install.sh from a checkout of idyll-org/Idyll.
EOF
}

detect_target() {
    os="$(uname -s)"
    arch="$(uname -m)"

    # Android says it is Linux, and its kernel is; its C library is not
    # glibc, and the Linux build will not run on it. Termux's `uname -o` is
    # the one that says so.
    if [ "$os" = "Linux" ] && [ "$(uname -o 2>/dev/null)" = "Android" ]; then
        case "$arch" in
            aarch64|arm64) echo "aarch64-linux-android"; return ;;
            *) err "no release build for Android on $arch; build from source with scripts/install.sh" ;;
        esac
    fi

    case "$os" in
        Darwin) os_part="apple-darwin" ;;
        Linux) os_part="unknown-linux-gnu" ;;
        *) err "no release build for $os; build Idyll from source with its scripts/install.sh" ;;
    esac

    # Rosetta reports x86_64 on Apple silicon; the native build is the one
    # to take.
    if [ "$os" = "Darwin" ] && [ "$arch" = "x86_64" ] \
        && [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || echo 0)" = "1" ]; then
        arch="arm64"
    fi

    case "$arch" in
        x86_64|amd64) arch_part="x86_64" ;;
        arm64|aarch64) arch_part="aarch64" ;;
        *) err "no release build for $arch; build from source with scripts/install.sh" ;;
    esac

    echo "${arch_part}-${os_part}"
}

# Check that `file` is the `asset` the release's `sums` file names, by its
# SHA-256, and stop if it is not.
verify() {
    file="$1"
    name="$2"
    sums="$3"
    # A line of `sha256sum`: the hash, two spaces (or a space and `*`), the
    # name. The one for this asset, and only an exact name.
    want="$(awk -v n="$name" '$2 == n || $2 == "*" n { print $1; exit }' "$sums")"
    [ -n "$want" ] || err "the release's SHA256SUMS has no line for $name, so the
       download cannot be checked and is not run"
    got="$(sha256_of "$file")"
    # Hex digits may be either case, depending on what made the file.
    want="$(echo "$want" | tr 'A-F' 'a-f')"
    got="$(echo "$got" | tr 'A-F' 'a-f')"
    if [ "$got" != "$want" ]; then
        err "$name does not match the release's checksum: it was cut short or
       changed on the way, and is not run.
       expected sha256 $want
       got      sha256 $got"
    fi
    say "checked $name: sha256 $got"
}

sha256_of() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | awk '{ print $1 }'
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | awk '{ print $1 }'
    elif command -v openssl >/dev/null 2>&1; then
        openssl dgst -sha256 -r "$1" | awk '{ print $1 }'
    else
        err "need sha256sum, shasum or openssl to check the download"
    fi
}

download() {
    if command -v curl >/dev/null 2>&1; then
        # curl sends a header given with -H to the host asked, and not on to
        # the host a release's download redirects to. The token is handed to
        # curl on its standard input (`-H @-`), never on its command line,
        # which any user of the machine can read; `printf` is the shell's
        # own, so it is on no command line either. `-q`, which only works
        # first, keeps a ~/.curlrc from turning on `verbose`, which would
        # print the header.
        if [ -n "${GITHUB_TOKEN:-}" ]; then
            printf 'Authorization: Bearer %s\n' "$GITHUB_TOKEN" \
                | curl -q --proto '=https' --proto-redir '=https' --tlsv1.2 -fsSL \
                    -H @- "$1" -o "$2"
        else
            curl -q --proto '=https' --proto-redir '=https' --tlsv1.2 -fsSL "$1" -o "$2"
        fi
    elif command -v wget >/dev/null 2>&1; then
        wget --https-only -q "$1" -O "$2"
    else
        err "need curl or wget"
    fi
}

say() {
    echo "$1"
}

err() {
    echo "error: $1" >&2
    exit 1
}

main "$@"
