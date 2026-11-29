# shellcheck shell=bash
# Sourced by the package build scripts: the package version from git.
# Needs ROOT, the repository root.

#######################################
# The Debian version, from git describe.  A pre-release tag's hyphen
# becomes a tilde (v1.2.0-rc.1 -> 1.2.0~rc.1), which Debian sorts
# before 1.2.0; a hyphen would start a Debian revision, sorting after.
# Globals:
#   ROOT
# Outputs:
#   The version.
#######################################
git_version() {
  local d
  if d=$(git -C "${ROOT}" describe --tags --long --match 'v[0-9]*' \
    2>/dev/null); then
    local tag=${d%-*-g*} rest=${d#"${d%-*-g*}"-}
    local n=${rest%%-*} hash=${rest#*-} version=${tag#v}
    version=${version//-/\~}
    if [[ "${n}" == 0 ]]; then
      echo "${version}"
    else
      echo "${version}+${n}.${hash}"
    fi
  else
    echo "0.0.0+$(git -C "${ROOT}" rev-list --count HEAD).g$(git -C "${ROOT}" rev-parse --short HEAD)"
  fi
}
