# shellcheck shell=bash
# Sourced by the package build scripts: the steps every package shares.
# Needs ROOT, the repository root.

#######################################
# The time every file in a package carries: SOURCE_DATE_EPOCH, else the
# last commit's.
# Globals:
#   ROOT
#   SOURCE_DATE_EPOCH
# Outputs:
#   Seconds since the epoch.
#######################################
deb_epoch() {
  echo "${SOURCE_DATE_EPOCH:-$(git -C "${ROOT}" log -1 --format=%ct)}"
}

#######################################
# Write usr/share/doc/NAME/copyright and changelog.gz into a staging tree.
# Globals:
#   ROOT
# Arguments:
#   The staging tree.
#   The package name.
#   The version.
#   The epoch (deb_epoch).
#######################################
deb_doc() {
  local stage=$1 name=$2 version=$3 epoch=$4
  local doc=${stage}/usr/share/doc/${name}
  mkdir -p "${doc}"
  cat >"${doc}/copyright" <<COPYRIGHT
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: ${name}
Source: https://github.com/charlieh0tel/centerclick-chrony

Files: *
Copyright: 2026 Christopher Hoover
License: GPL-2
 This program is free software; you can redistribute it and/or modify it
 under the terms of version 2 of the GNU General Public License as
 published by the Free Software Foundation.
 .
 On Debian systems, the full text of the GNU General Public License
 version 2 can be found in /usr/share/common-licenses/GPL-2.
COPYRIGHT

  cat >"${doc}/changelog" <<CHANGELOG
${name} (${version}) unstable; urgency=medium

  * Built from centerclick-chrony $(git -C "${ROOT}" rev-parse --short HEAD).

 -- Christopher Hoover <ch@murgatroid.com>  $(date -u -R -d "@${epoch}")
CHANGELOG
  gzip -9n "${doc}/changelog"
}

#######################################
# Write DEBIAN/md5sums (every file outside /etc, whose files are
# conffiles), set every mtime to the epoch, and build the package.
# Arguments:
#   The staging tree, with DEBIAN/control and the maintainer scripts.
#   The epoch (deb_epoch).
#   The package file to write.
#######################################
deb_pack() {
  local stage=$1 epoch=$2 deb=$3
  (cd "${stage}" && find . -path ./DEBIAN -prune -o -path ./etc -prune \
    -o -type f -printf '%P\n' | sort | xargs md5sum) \
    >"${stage}/DEBIAN/md5sums"

  # Reproducible: every mtime at the epoch.
  find "${stage}" -exec touch -h -d "@${epoch}" {} +

  SOURCE_DATE_EPOCH=${epoch} dpkg-deb --root-owner-group -Zxz --build \
    "${stage}" "${deb}" >/dev/null
}
