# package

`ntp250-config`: the NTP250 configuration as a Debian package (architecture
`all`).  The image build installs it; boards upgrade it through apt.  It
depends on the kernel package of `image/sources.sh` (`linux-image-KREL`,
built by `image/build.sh kernel`), so an upgrade brings that kernel.  It
depends on `ntp250-panel` too.

`ntp250-panel`: the front panel daemon (`panel/`) as a Debian package
(architecture `arm64`); the image build installs it.

## Build

```
package/build-ntp250-config.sh OUTDIR [VERSION]
```

Writes `OUTDIR/ntp250-config_VERSION_all.deb` and prints its path.  Needs
`dpkg-deb` and git.  Reproducible: every mtime is the last commit's time
(`SOURCE_DATE_EPOCH` overrides).  Steps every package shares (copyright,
changelog, md5sums, mtimes, `dpkg-deb`): `package/deb.sh`.

```
package/build-ntp250-panel.sh OUTDIR [VERSION]
```

Writes `OUTDIR/ntp250-panel_VERSION_arm64.deb` and prints its path.  Needs
`cargo` (rustup; toolchain from `panel/rust-toolchain.toml`, target
`aarch64-unknown-linux-gnu`), `readelf`, `dpkg-deb` and git; on a host
other than arm64, `aarch64-linux-gnu-gcc` as linker
(`CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER` overrides).
Reproducible for a given toolchain: `cargo build --locked`, source and
cargo home paths remapped, mtimes as above.  `Depends: libc6 (>= V)`, V
the newest `GLIBC_*` symbol version in the binary.

Version from `git_version` (`package/version.sh`, shared by the package
build scripts):

| VERSION source | Version |
|---|---|
| tag `v1.2.0` on HEAD | `1.2.0` |
| N commits after `v1.2.0` | `1.2.0+N.gHASH` |
| tag `v1.2.0-rc.1` (pre-release) | `1.2.0~rc.1`, before `1.2.0` |
| no `v*` tag | `0.0.0+N.gHASH` (N commits in all) |
| argument | as given |

## Contents

| Path | Role |
|---|---|
| `ntp250-config/root/` | file tree (layout: `image/README.md` "Config layout") |
| `ntp250-config/control` | control file; `@VERSION@` and `@KREL@` substituted |
| `ntp250-config/preinst` | on upgrade: checksums of installed files to `/run/ntp250-config.sums` |
| `ntp250-config/postinst` | runs `ntp250-extlinux`; enables the `ntp250-*` units (`deb-systemd-helper`); on upgrade restarts only services whose files changed |
| `ntp250-config/postrm` | mask its units on remove, purge their state on purge |
| `ntp250-panel/root/` | file tree besides the binary: `ntp250-panel.service` |
| `ntp250-panel/control` | control file; `@VERSION@` and `@GLIBC@` substituted |
| `ntp250-panel/postinst` | enables `ntp250-panel.service` (`deb-systemd-helper`); restarts it (also on first install: replaces the panel of an older `ntp250-config`) |
| `ntp250-panel/prerm`, `postrm` | stop the panel on remove; mask on remove, purge state on purge |
| `linux-image/` | kernel package maintainer scripts (`image/build.sh` substitutes `@KREL@`): run the kernel hooks |

Every file under `/etc` is a conffile (`/etc/chrony/conf.d/ntp250.conf`,
`/etc/apt/apt.conf.d/52ntp250-unattended-upgrades`, `/etc/fw_env.config`).

`/usr/sbin/ntp250-panel` and `ntp250-panel.service` belong to
`ntp250-panel`; `ntp250-config` up to `0.3.5~rc.1` shipped them (the
script).  `ntp250-panel`: `Replaces`, `Breaks: ntp250-config (<<
0.3.5~rc.1+1~)`; `ntp250-config`: `Depends: ntp250-panel`.  On the
upgrade from such an `ntp250-config`, apt installs `ntp250-panel`;
the unit keeps its `deb-systemd-helper` enabled state, and
`ntp250-panel` postinst restarts it.

## Upgrade actions

| Files changed | Action |
|---|---|
| `ntp250.conf` (chrony), `chrony.env`, chrony drop-in | `try-restart chrony` |
| `gpsd.env`, gpsd drop-in | `try-restart gpsd` |
| `chronymond.env`, `chronymon-web.env`, their drop-ins | `try-restart` that service |
| `nftables.conf`, nftables drop-in | `try-reload-or-restart nftables` |
| resolved drop-in, `*.dnssd` | `try-restart systemd-resolved` |
| `10-ethernet.network` | `networkctl reload` |
| `ntp250-tuning` (script or unit) | `try-restart ntp250-tuning` |
| GPS setup, GPIO init, journald, systemd, repart, serial consoles | next boot |

A failed restart is logged (`ntp250-config: failed: ...`) and does not fail
the upgrade.

## Release

`.github/workflows/release.yml`, on every push to `main` and pull request:

| Job | Runner | Does |
|---|---|---|
| `kernel` | `ubuntu-24.04-arm` (native) | `image/build.sh kernel`; package cached under its release and `LINUX_INPUTS_SHA256`, so a hit only checks the inputs; artifact `linux-image` |
| `panel` | `ubuntu-24.04-arm` (native) | Rust from `dtolnay/rust-toolchain` (pinned by commit), toolchain of `panel/rust-toolchain.toml`; `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test`; `build-ntp250-panel.sh`; artifact `ntp250-panel` |
| `deb` | `ubuntu-latest` | actionlint 1.7.12 on the workflows; shellcheck (default severity); `mypy --strict` on every tracked `*.py`, `*.pyi` and `#!...python` script (none yet); `build-ntp250-config.sh`; artifact `ntp250-config` |
| `image` | `ubuntu-24.04-arm`, `debian:trixie` container, privileged | `v*` tag only: `image/build.sh uboot kernel config rootfs image` with the `kernel` and `panel` jobs' packages; no SSH key; artifact `ntp250-image` (`ntp250-TAG.img.xz`, `ntp250-TAG.img.sha256` of the uncompressed image) |
| `release` | `ubuntu-latest` | `v*` tag only: GitHub release with every package (apt-repo takes each repository's latest release only) and the image |
| `trigger-apt-repo` | `ubuntu-latest` | `v*` tag without a hyphen: starts the apt-repo rebuild (`APT_REPO_TOKEN`) |

A tag with a hyphen is a pre-release, not published to apt.
