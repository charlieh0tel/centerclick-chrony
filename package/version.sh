# shellcheck shell=bash
# Sourced by the package build scripts: the package version from git.
# Needs ROOT, the repository root.

#######################################
# The Debian version, from git describe.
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
    local n=${rest%%-*} hash=${rest#*-}
    if [[ "${n}" == 0 ]]; then
      echo "${tag#v}"
    else
      echo "${tag#v}+${n}.${hash}"
    fi
  else
    echo "0.0.0+$(git -C "${ROOT}" rev-list --count HEAD).g$(git -C "${ROOT}" rev-parse --short HEAD)"
  fi
}
