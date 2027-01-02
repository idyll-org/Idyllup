# idyllup

`idyllup` installs and updates [Idyll](https://github.com/idyll-org/Idyll):
the `idyll` toolchain, its tools, and the runtimes Idyll runs programs on. It
is to `idyll` what `rustup` is to `cargo`: `idyll` builds packages and knows
nothing about installing itself; `idyllup` looks after which versions you
have, and where.

## Install

**macOS, Linux and Android (Termux)**

```sh
curl -fsSL https://raw.githubusercontent.com/idyll-org/Idyllup/main/scripts/idyllup-init.sh | sh
```

**Windows** (in PowerShell or a command prompt)

```powershell
powershell -ExecutionPolicy Bypass -c "irm https://raw.githubusercontent.com/idyll-org/Idyllup/main/scripts/idyllup-init.ps1 | iex"
```

Or download `idyllup-x86_64.exe` (`idyllup-aarch64.exe` on an ARM machine)
from the [latest release](https://github.com/idyll-org/Idyllup/releases/latest)
and run it.

Both scripts download `idyllup` for the machine they run on, check it against
the release's `SHA256SUMS`, and stop without running it if it does not match.
Options go after `sh -s --` on macOS and Linux, and on Windows after the
script run as a script block:

```sh
curl -fsSL https://raw.githubusercontent.com/idyll-org/Idyllup/main/scripts/idyllup-init.sh | sh -s -- --bundle
```

```powershell
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/idyll-org/Idyllup/main/scripts/idyllup-init.ps1))) --bundle
```

`--bundle` installs every tool at once, `--no-modify-path` leaves your `PATH`
alone, and `--help` lists the rest. Either way you get `idyll` and `idyllup`
in `~/.idyll/bin` (`%USERPROFILE%\.idyll\bin` on Windows), added to your
`PATH` by a line in each shell profile that sources `~/.idyll/env` (on
Windows, the user's `PATH` in the registry). Open a new terminal afterwards.

```sh
idyllup update      # bring Idyll, its runtimes and idyllup up to date
idyllup uninstall   # remove them all, and the PATH entry
```

## AI disclosure

idyllup is written with AI coding agents: Anthropic's Claude, through Claude
Code. Most of the code, the tests, the documentation and the commit messages in
this repository were written by an agent, under the direction of the project's
author, who decides the design and what goes in. Read it, and rely on it, with
that in mind.

## Using it

```sh
idyllup install              # the latest Idyll
idyllup install nightly      # or a channel: stable, nightly or edge
idyllup update               # bring everything, and idyllup itself, up to date
idyllup default nightly      # follow the nightly builds from now on
idyllup list                 # every toolchain installed
idyllup remove idyll <tc>    # take one away
idyllup show                 # what is installed, and where
idyllup which                # the path to the idyll it runs, or `which glade`
idyllup vscode               # Idyll's VS Code extension, and the server it runs
idyllup tui                  # all of it, in a window
idyllup uninstall            # remove what idyllup put in place, and the PATH entry
```

Toolchains are kept side by side: `install` keeps the default it replaces
beside the new one, `update` replaces it, and `default` picks which one is
on the `PATH`. Channels are `stable` (the newest release with a version),
`nightly` (master, each night) and `edge` (master, each time it moves).
Every tool is published on all three, idyllup too: `update` brings the
idyllup of the channel Idyll follows, or its newest stable release where that
channel has no idyllup for your machine yet.
Where a channel's newest release has no build for your machine yet (an
Apple-silicon build may come a little after the rest), the newest build of the
channel that there is for it, kept under the tag `<channel>-<target>`, is
installed instead, and that is said.
A stable Idyll that runs its programs on a runtime idyllup does not install is
passed over for the newest nightly, which is then followed; `idyllup default
stable` goes back.
So is a stable release with no build for your machine at all (0.1.0-alpha has
none for Android), where no Idyll is installed and stable was not asked for by
name: the newest nightly that has a build for it is installed and followed, or
failing that the newest edge, and that is said. `idyllup install stable` still
asks for stable, and says how to take a nightly instead.

| tool        | from               | what it is                                         |
| ----------- | ------------------ | -------------------------------------------------- |
| `idyll`     | `idyll-org/Idyll`  | the language: compiler, build tool, language server |
| `idyll-fmt` | `idyll-org/Idyll`  | the formatter on its own                            |
| `glade`     | `idyll-org/Glade`  | the runtime Idyll runs programs on: bytecode and a JIT |
| `silo`      | `idyll-org/Silo`   | the native runtime release builds use              |
| `idyllup`   | `idyll-org/Idyllup`| this installer, updated on its own                 |

`idyllup install bundle` installs Idyll and the tools of its release in one
step; a tool the release does not hold is passed over, and said to be.

## Runtimes

Idyll programs run on two runtimes, each released from a repository of its
own: Glade (`glade`, idyll-org/Glade), which the REPL and debug builds run
on, and Silo (`silo`, idyll-org/Silo), which release builds are compiled
with. Each publishes under the channel tags Idyll does, its nightly under
`nightly` and named `nightly <day> <commit>`, with one archive per target,
`glade-<target>.tar.gz` and `silo-<target>.tar.gz` (`.zip` on Windows),
each holding the one executable.

An Idyll release archive carries a `requires` file naming the runtime builds
it needs, one per line, any line for a runtime being enough for that runtime:

```text
glade nightly 2026-12-21     a nightly glade, built that day or later
silo nightly 2026-12-21      a nightly silo, built that day or later
silo 0.1.0                   (or) a stable silo, 0.1.0 or later
```

A `nightly` line is met by an edge build of that day too, and a stable build
only by a line with a version.

Installing an Idyll installs what its `requires` names: for each runtime, a
build already installed that meets it, or else the newest of the runtime's
channel if that meets it, or else its newest nightly. A runtime installed
this way goes beside the default rather than in its place, and becomes the
default only where there was none. If no release of a runtime meets what the
Idyll needs, the Idyll is not installed, as it could not run its programs; a
name in `requires` that is no runtime idyllup knows is said, and left to you.

`idyll` finds its runtimes beside itself. idyllup writes, beside every
`idyll` it installs (in `bin` and under `toolchains/`), a link file per
runtime, `idyll.glade` and `idyll.silo`, whose first line is the absolute
path of the runtime executable that Idyll is to run; the rest is a comment.
`idyll` reads that first; with no link file it runs the `glade` or `silo`
beside it, then the one on the `PATH`, and `IDYLL_GLADE` or `IDYLL_SILO`
names another over all of these. Making another runtime the default, or
removing one, writes the link files again; a runtime that an installed Idyll
still needs is not removed.

## Checking downloads

Every download idyllup makes -- an Idyll or a tool's archive, a runtime, the
VS Code extension, a new idyllup -- is checked against the `SHA256SUMS` of the
release it comes from (one `<sha256>  <file>` line per file, as `sha256sum`
writes it), and refused, with nothing installed, if it is not what that
says or if `SHA256SUMS` does not list it. A release published before its
repository listed checksums has no `SHA256SUMS`: what comes from one is
installed with a warning, or refused with `IDYLLUP_REQUIRE_CHECKSUMS=1`
(`IDYLL_REQUIRE_CHECKSUMS=1`, which Idyll's install script reads, does the
same). idyllup's own releases have always listed theirs, so a new idyllup
from a release without one is always refused.

## The home

Everything goes in `~/.idyll`, or `$IDYLL_HOME`, the same directory `idyll`
keeps its own things in:

```text
~/.idyll/
  bin/          on the PATH: idyllup, and each tool's default toolchain
  env           the PATH line shell profiles source
  toolchains/   every toolchain installed, by tool and name
  git/ cache/   idyll's: fetched dependencies, the compiled standard library
  lib/          the runtimes': the libraries they build programs with
  src/          the checkout Idyll's own install script builds from
```

`idyllup uninstall` takes away only what it put there, and leaves the last
three lines be. It works with an `idyll` built from source by Idyll's
`scripts/install.sh`, which installs into the same `bin` and writes the same
`env` file: such an `idyll` is listed as `legacy` until a release takes its
place.

## Building

```sh
cargo build --release
cargo test
```

idyllup depends on no Idyll crate, and downloads through `curl` and `tar`,
which ship with macOS, essentially every Linux, and Windows 10 1803 and later.
