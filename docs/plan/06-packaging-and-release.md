# 06 — Cross-platform packaging and release pipeline

Status: **planned**.

## Goal

Add the complete `kryptic-sh` release and distribution pipeline matching
`hrdr/.github/workflows/ci.yml` and `lyr/.github/workflows/ci.yml`: multi-target
release archives (`.tar.gz`, `.zip`, `.deb`, `.rpm`, `.apk`), cross-arch smoke
verification, and automated publishing on `v*` tags to GitHub Releases,
crates.io (`hudr`), Homebrew (`kryptic-sh/homebrew-tap`), Scoop
(`kryptic-sh/scoop-bucket`), and the AUR (`hudr-bin`), gated by
`tag-release-status`.

## Package templates & manifest metadata

```
pkg/
├── alpine/
│   └── APKBUILD.in
├── aur/
│   ├── .gitignore
│   ├── LICENSE
│   └── PKGBUILD-bin.in
├── homebrew/
│   └── hudr.rb.in
└── scoop/
    └── hudr.json.in
```

- **`Cargo.toml` packaging metadata:**
  - `[package.metadata.deb]`: installs `target/release/hudr` (`755` ->
    `usr/bin/`), `README.md`, `LICENSE`, `pkgext/hudr.1`
    (`usr/share/man/man1/`), and bash/zsh/fish completions.
  - `[package.metadata.generate-rpm]`: matching binary, docs, license, man page,
    and shell completion assets.
  - Complete crates.io metadata: `description`, `license = "MIT"`, `repository`,
    `homepage = "https://www.kryptic.sh/projects/hudr/"`,
    `readme = "README.md"`, `keywords`
    (`["statusline", "cli", "llm", "claude", "tui"]` — max 5 per crates.io),
    `categories = ["command-line-utilities"]`.
- **`pkg/aur/PKGBUILD-bin.in` (`hudr-bin`):**
  - `arch=('x86_64' 'aarch64')`, `provides=("hudr=$pkgver")`,
    `conflicts=('hudr')`, pulls
    `hudr-v${pkgver}-{x86_64,aarch64}-unknown-linux-gnu.tar.gz` from GitHub
    Releases with pinned `{SHA256_X86_64}` / `{SHA256_AARCH64}`.
- **`pkg/homebrew/hudr.rb.in` (`Formula/hudr.rb` in
  `kryptic-sh/homebrew-tap`):**
  - `depends_on :macos`, `on_arm` (`aarch64-apple-darwin`) and `on_intel`
    (`x86_64-apple-darwin`) outside `on_macos` (so Homebrew tap-load checks pass
    on Linux too, matching `hrdr.rb.in` and `gpur.rb.in`).
  - `install` installs `bin.install "hudr"`, generates bash/zsh/fish completions
    from the installed binary via
    `generate_completions_from_executable(bin/"hudr", "--completions", shells: [:bash, :zsh, :fish])`,
    and writes
    `(man1/"hudr.1").write Utils.safe_popen_read(bin/"hudr", "--man")` (matching
    `hrdr/pkg/homebrew/hrdr.rb.in`).
  - `test` block asserts `hudr --version` and pipes `'{}'` into `hudr`.
- **`pkg/scoop/hudr.json.in` (`bucket/hudr.json` in
  `kryptic-sh/scoop-bucket`):**
  - 64-bit `x86_64-pc-windows-msvc.zip`, `bin: "hudr.exe"`, `checkver` +
    `autoupdate` pointing at `$url.sha256`.
- **`pkg/alpine/APKBUILD.in`:**
  - Packages `x86_64-unknown-linux-musl` static release binary into `.apk`
    uploaded back to the GitHub Release.

## CI build & publish jobs (`.github/workflows/ci.yml`)

### Dry-run artifact build on every `main` push and `v*` tag (`build` + `smoke-cross` + `package`)

- **Release targets (`build`):**
  - `x86_64-unknown-linux-gnu` (`cargo-zigbuild`, `glibc 2.28`, `.tar.gz`,
    `.deb`, `.rpm`)
  - `aarch64-unknown-linux-gnu` (`cargo-zigbuild`, `glibc 2.28`, `.tar.gz`,
    `.deb`, `.rpm`)
  - `x86_64-unknown-linux-musl` (`cargo-zigbuild`, static `.tar.gz`)
  - `aarch64-unknown-linux-musl` (`cargo-zigbuild`, static `.tar.gz`)
  - `x86_64-pc-windows-msvc` (native MSVC, `.zip` with LF `.sha256` file via
    `[IO.File]::WriteAllText` so `sha256sum -c` succeeds cleanly, per `lyr`'s
    fix)
  - `aarch64-apple-darwin` (native, `MACOSX_DEPLOYMENT_TARGET=11.0`, `.tar.gz`)
  - `x86_64-apple-darwin` (native, `MACOSX_DEPLOYMENT_TARGET=10.15`, `.tar.gz`)
- **Tag-version guard:** fails immediately if `refs/tags/v*` disagrees with
  `Cargo.toml` `version`. Branch slashes sanitized (`${GITHUB_REF_NAME//\//-}`)
  so `workflow_dispatch` on a `wip/*` branch never breaks `tar` (per `hrdr`'s
  fix).
- **`smoke-cross`:** downloads cross-compiled `aarch64-unknown-linux-gnu` onto
  `ubuntu-24.04-arm` and `x86_64-apple-darwin` onto `macos-15-intel`, verifies
  `sha256sum -c`, unpacks, and runs `./hudr --version` and `echo '{}' | ./hudr`.
- **`package`:** runs `cargo package --locked` on every `main` push so crates.io
  packaging breakage is caught before any tag is cut.

### Tag-gated publish jobs (`refs/tags/v*`, `environment: release`)

1. **`publish-github-release`:** `needs`
   `[changes, fmt, clippy, deny, audit, machete, leak-guard, smoke, test, build, smoke-cross, package]`;
   generates `completions-man.tar.gz` and publishes all archives and checksums
   via `softprops/action-gh-release`.
2. **`publish-crates`:** idempotent check against
   `https://crates.io/api/v1/crates/hudr/$VERSION` (with explicit
   `-A "hudr-release-ci"` User-Agent so crates.io does not 403),
   `cargo publish --locked`, and exact RFC 1123 `try again after ... GMT` 429
   retry loop.
3. **`aur-bin`:** digest-pinned `archlinux:latest` container (`pacman -Syu`),
   renders `PKGBUILD` + `.SRCINFO`, pushes to
   `ssh://aur@aur.archlinux.org/hudr-bin.git` with inline `$HOME/.ssh`
   `GIT_SSH_COMMAND` and pinned `aur.archlinux.org` host keys.
4. **`brew-tap`:** renders `Formula/hudr.rb` and pushes to
   `git@github.com:kryptic-sh/homebrew-tap.git` with pinned `github.com` host
   keys.
5. **`scoop-bucket`:** renders `bucket/hudr.json` and pushes to
   `git@github.com:kryptic-sh/scoop-bucket.git` with pinned `github.com` host
   keys.
6. **`alpine`:** digest-pinned `alpine:latest` container, signs and builds
   `hudr-*.apk` and uploads it to the GitHub Release.
7. **`tag-release-status`:** `if: always()` aggregate job listing
   `[changes, fmt, clippy, machete, deny, audit, test, leak-guard, smoke, build, smoke-cross, package, publish-github-release, publish-crates, aur-bin, brew-tap, scoop-bucket, alpine]`
   in `needs` and requiring every single result to equal `"success"`, ensuring
   BCTP step 6 cannot mask a skipped or failed check or channel.

## Pre-cut checklist (before first `BCTP` / `v0.1.0`)

- Grant `kryptic-sh/hudr` access to org secrets `AUR_SSH_KEY`, `BREW_SSH_KEY`,
  `SCOOP_SSH_KEY`, and `CARGO_REGISTRY_TOKEN` under a tag-restricted `release`
  GitHub environment, and initialize `hudr-bin` on the AUR.
- Document installation (`cargo install hudr`,
  `brew install kryptic-sh/tap/hudr`,
  `scoop bucket add kryptic-sh https://github.com/kryptic-sh/scoop-bucket && scoop install kryptic-sh/hudr`,
  `paru -S hudr-bin` / `yay -S hudr-bin`) and harness setup snippets (`agy`,
  `claude`, `codex`, `hrdr`) in `README.md`.

## Exit checks

1. Push to `main` runs every `build` target, `smoke-cross`, and `package`
   (`cargo package --locked`) green before any tag is created.
2. First `v0.1.0` cut passes `tag-release-status` and lands verified artifacts
   on GitHub Releases, crates.io (`hudr`), `kryptic-sh/homebrew-tap`,
   `kryptic-sh/scoop-bucket`, and AUR (`hudr-bin`).
