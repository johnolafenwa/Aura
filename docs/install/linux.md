# Install Aura On Linux

The Aura 0.19 preview supports Ubuntu 24.04 and compatible Linux
distributions that use glibc, on x86-64 and arm64. The release has no
archive for a musl host such as Alpine.

## 1. Confirm The Host

```bash
uname -s
uname -m
```

On a supported host, the output is `Linux`, then `x86_64`, `amd64`,
`aarch64`, or `arm64`.

## 2. Install Download And Verification Tools

On Ubuntu 24.04:

```bash
sudo apt update
sudo apt install -y curl ca-certificates tar coreutils
```

`coreutils` provides `sha256sum`, which the installer uses to verify the
downloaded archive.

## 3. Install Aura

```bash
curl --proto '=https' --tlsv1.2 -fsSL https://johnolafenwa.github.io/Aura/install.sh | sh
```

The installer selects `x86_64-unknown-linux-gnu` and downloads the archive
and `SHA256SUMS`. It rejects the archive if the checksum does not match, and
otherwise installs under `~/.local`.

To build programs for another Linux target with `aura build --target`,
name the target and the installer adds its target pack:

```bash
curl --proto '=https' --tlsv1.2 -fsSL https://johnolafenwa.github.io/Aura/install.sh | sh -s -- --target x86_64-unknown-linux-musl
```

## 4. Add Aura To Bash

Add `~/.local/bin` to your login environment. You only need to do this once:

```bash
grep -qxF 'export PATH="$HOME/.local/bin:$PATH"' "$HOME/.profile" || \
  printf '%s\n' 'export PATH="$HOME/.local/bin:$PATH"' >> "$HOME/.profile"
export PATH="$HOME/.local/bin:$PATH"
```

New login shells read `~/.profile`. The last command updates the current
terminal right away.

## 5. Verify The Installation

```bash
command -v aura
aura --version
```

The version begins with `aura 0.19.0-preview`.

## 6. Run A Program

Create `hello.au`:

```aura
def main():
    print("hello from Aura on Linux")
```

Run it:

```bash
aura run hello.au
```

## 7. Enable Native Builds

Direct native execution needs a C compiler and linker. Install them:

```bash
sudo apt install -y build-essential
```

Check the toolchain, then build and run the example:

```bash
cc --version
aura build -o hello hello.au
./hello
```

## 8. Install A Solver For `aura verify`

`aura verify` proves a program's [contracts](/manual/contracts) with an SMT
solver, a program that answers logic questions. Install Z3:

```bash
sudo apt install -y z3
z3 --version
```

Save this as `clamp.au` and prove it:

```aura
def clamp(x: int64, lo: int64, hi: int64) -> int64:
    requires lo <= hi
    ensures lo <= result and result <= hi
    if x < lo:
        return lo
    if x > hi:
        return hi
    return x
```

```bash
aura verify clamp.au
```

The last line of the report says that every check is proved. See
[Verification](/manual/verification).

## Install With apt Or Homebrew Instead

On Ubuntu 24.04 or later and Debian 13 or later, you can install Aura from
its [apt repository](/install/package-managers#apt). On other glibc Linux
hosts, use [Homebrew](/install/package-managers#homebrew).

## Upgrade Aura

```bash
aura upgrade
aura --version
```

`aura upgrade` downloads the current installer and verifies the published
release checksums. It then replaces the compiler and bundled runtime in the
same install prefix. If Aura lives in a custom location, set
`AURA_INSTALL_PREFIX` when you upgrade. If apt or Homebrew installed Aura,
`aura upgrade` prints the package manager's upgrade command, which is the
one to use.

## Troubleshooting

### `aura: command not found`

```bash
ls -l "$HOME/.local/bin/aura"
export PATH="$HOME/.local/bin:$PATH"
```

To make the fix permanent, add the export to the startup file your shell
reads.

### `sha256sum` is missing

Install `coreutils`, then run the installer again:

```bash
sudo apt install -y coreutils
```

### The archive will not start on the distribution

The published Linux binaries target x86-64 and arm64 glibc systems. Check the
architecture with `uname -m` and the C library with `ldd --version`. Alpine
Linux and other musl systems cannot run `aura` itself. To build a program
for them, use `aura build --target` on a glibc host.

`aura` links LLVM statically, and it also loads `libstdc++.so.6`,
`libz.so.1`, and `libzstd.so.1`. Ubuntu installs all three by default. To
find a missing one, run `ldd`. To install them on Ubuntu:

```bash
ldd "$HOME/.local/bin/aura"
sudo apt install -y libstdc++6 zlib1g libzstd1
```

Continue with the [VS Code extension guide](/install/vscode) or
[Hello, world](/book/ch01-02-hello-world).
