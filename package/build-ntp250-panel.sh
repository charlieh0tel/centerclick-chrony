#!/bin/bash
# Build ntp250-panel_VERSION_arm64.deb: panel/ built for arm64 as
# /usr/sbin/ntp250-panel, package/ntp250-panel/root as the rest of the
# file tree, package/ntp250-panel/ for control and maintainer scripts.
# Usage: package/build-ntp250-panel.sh OUTDIR [VERSION]
# VERSION defaults to git_version (package/version.sh).
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
readonly ROOT
readonly META=${ROOT}/package/ntp250-panel
readonly TREE=${META}/root
readonly NAME=ntp250-panel
readonly CRATE=${ROOT}/panel
readonly TARGET=aarch64-unknown-linux-gnu
# Cross linker on a host other than arm64.
readonly CROSS_LINKER=aarch64-linux-gnu-gcc
# shellcheck source=version.sh
source "${ROOT}/package/version.sh"
# shellcheck source=deb.sh
source "${ROOT}/package/deb.sh"

# The staging tree; global for the EXIT trap.
stage=

#######################################
# Build the binary for arm64 with the crate's pinned toolchain; source
# and cargo home paths remapped, so the binary does not depend on where
# it was built.
# Globals:
#   CARGO_HOME
#   CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER
#   CRATE
#   CROSS_LINKER
#   HOME
#   ROOT
#   TARGET
# Outputs:
#   The binary's path.
#######################################
build() {
  local cargo_home=${CARGO_HOME:-${HOME}/.cargo}
  if [[ $(uname -m) != aarch64 ]]; then
    export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=${CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER:-${CROSS_LINKER}}
  fi
  # In the crate: rustup reads rust-toolchain.toml from the directory.
  (cd "${CRATE}" \
    && RUSTFLAGS="--remap-path-prefix=${ROOT}=/src --remap-path-prefix=${cargo_home}=/cargo" \
      cargo build --release --locked --target "${TARGET}" \
      --target-dir "${CRATE}/target" >&2)
  echo "${CRATE}/target/${TARGET}/release/${NAME}"
}

#######################################
# The newest glibc symbol version a binary needs.
# Arguments:
#   The binary.
# Outputs:
#   The version, e.g. 2.34.
#######################################
glibc_version() {
  readelf -V --wide "$1" | grep -o 'GLIBC_[0-9.]*[0-9]' | sed 's/^GLIBC_//' \
    | sort -Vu | tail -n 1
}

main() {
  local out version epoch bin glibc deb
  if (( $# < 1 || $# > 2 )); then
    echo "usage: $0 OUTDIR [VERSION]" >&2
    exit 2
  fi
  out=$1
  version=${2:-$(git_version)}
  mkdir -p "${out}"

  bin=$(build)
  glibc=$(glibc_version "${bin}")
  [[ -n "${glibc}" ]] || { echo "no glibc version in ${bin}" >&2; exit 1; }

  stage=$(mktemp -d)
  trap 'rm -rf "${stage}"' EXIT

  cp -r "${TREE}/." "${stage}/"
  mkdir -p "${stage}/usr/sbin"
  cp "${bin}" "${stage}/usr/sbin/${NAME}"
  epoch=$(deb_epoch)
  deb_doc "${stage}" "${NAME}" "${version}" "${epoch}"

  # Modes from the tree's intent, not the checkout's umask: the binary
  # 755, other files 644, directories 755.
  find "${stage}" -type d -exec chmod 755 {} +
  find "${stage}" -type f -exec chmod 644 {} +
  chmod 755 "${stage}/usr/sbin/${NAME}"

  mkdir "${stage}/DEBIAN"
  sed -e "s/@VERSION@/${version}/" -e "s/@GLIBC@/${glibc}/" "${META}/control" \
    >"${stage}/DEBIAN/control"
  install -m 755 "${META}/postinst" "${META}/prerm" "${META}/postrm" \
    "${stage}/DEBIAN/"

  deb=${out}/${NAME}_${version}_arm64.deb
  deb_pack "${stage}" "${epoch}" "${deb}"
  echo "${deb}"
}

main "$@"
