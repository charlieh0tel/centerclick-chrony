#!/bin/bash
# Build ntp250-config_VERSION_all.deb: package/ntp250-config/root as
# the file tree, package/ntp250-config/ for control and maintainer scripts.
# Usage: package/build-ntp250-config.sh OUTDIR [VERSION]
# VERSION defaults to the latest v* tag (v1.2.0 -> 1.2.0; commits after
# it -> 1.2.0+N.gHASH; no tag -> 0.0.0+N.gHASH).
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
readonly ROOT
readonly META=${ROOT}/package/ntp250-config
readonly TREE=${META}/root
readonly NAME=ntp250-config
# The kernel this package depends on (image/sources.sh).
# shellcheck source=../image/sources.sh
source "${ROOT}/image/sources.sh"
readonly KREL=${LINUX_VERSION}${LINUX_LOCALVERSION}
# shellcheck source=version.sh
source "${ROOT}/package/version.sh"
# shellcheck source=deb.sh
source "${ROOT}/package/deb.sh"

# The staging tree; global for the EXIT trap.
stage=

main() {
  local out version epoch deb
  if (( $# < 1 || $# > 2 )); then
    echo "usage: $0 OUTDIR [VERSION]" >&2
    exit 2
  fi
  out=$1
  version=${2:-$(git_version)}
  mkdir -p "${out}"

  stage=$(mktemp -d)
  trap 'rm -rf "${stage}"' EXIT

  cp -r "${TREE}/." "${stage}/"
  epoch=$(deb_epoch)
  deb_doc "${stage}" "${NAME}" "${version}" "${epoch}"

  # Modes from the tree's intent, not the checkout's umask: scripts 755,
  # other files 644, directories 755.
  find "${stage}" -type d -exec chmod 755 {} +
  find "${stage}" -type f -exec chmod 644 {} +
  chmod 755 "${stage}"/usr/sbin/* "${stage}"/usr/share/kernel/*/*

  mkdir "${stage}/DEBIAN"
  sed -e "s/@VERSION@/${version}/" -e "s/@KREL@/${KREL}/" "${META}/control" \
    >"${stage}/DEBIAN/control"
  install -m 755 "${META}/preinst" "${META}/postinst" "${META}/prerm" \
    "${META}/postrm" "${stage}/DEBIAN/"
  # Every file under /etc is a conffile.
  (cd "${stage}" && find etc -type f | sort | sed 's|^|/|') \
    >"${stage}/DEBIAN/conffiles"

  deb=${out}/${NAME}_${version}_all.deb
  deb_pack "${stage}" "${epoch}" "${deb}"
  echo "${deb}"
}

main "$@"
