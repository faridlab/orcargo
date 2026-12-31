#!/bin/sh
# Installs orcargo from a release on GitHub, after comparing its checksum. Asks for no password and changes no other file.
#   ORCARGO_VERSION   the version, such as 0.18.0 (otherwise the latest)
#   ORCARGO_FOLDER    where the program goes (required for --check and --upgrade)
set -eu

# In a function, so a download that stops halfway runs nothing.
main() {
  case "${1:-}" in
    "") mode=install ;;
    --check) mode=check ;;
    --upgrade) mode=upgrade ;;
    *) stop "usage: sh install.sh [--check | --upgrade]" ;;
  esac
  [ "$#" -le 1 ] || stop "usage: sh install.sh [--check | --upgrade]"
  unset ORCARGO_SECRET
  releases=${ORCARGO_RELEASES:-https://github.com/faridlab/orcargo/releases}
  folder=${ORCARGO_FOLDER:-}
  if [ -z "$folder" ]; then
    [ "$mode" = install ] || stop "set ORCARGO_FOLDER to the directory of the installed binary"
    if [ -d /usr/local/bin ] && [ -w /usr/local/bin ]; then
      folder=/usr/local/bin
    else
      folder=$HOME/.local/bin
    fi
  fi
  case "$folder" in
    /*) ;;
    *) folder=$PWD/$folder ;;
  esac
  if [ "$mode" != install ]; then
    [ -z "${ORCARGO_VERSION:-}" ] || stop "unset ORCARGO_VERSION to check or apply the latest release"
    read_installed
    installed=$version
    url=$(curl -fsSL --max-time 20 -o /dev/null -w '%{url_effective}' "$releases/latest") ||
      stop "could not check the latest published release"
    case "$url" in
      "$releases"/tag/v*) latest=${url#"$releases"/tag/v} ;;
      *) stop "the latest release did not resolve to a release tag" ;;
    esac
    stable_version "$latest" || stop "the latest release must have a tag like v0.6.0"
    if ! newer "$latest" "$installed"; then
      printf 'Installed Orcargo %s. Latest published release %s. No upgrade available.\n' "$installed" "$latest"
      return
    fi
    printf 'Orcargo %s is available (installed %s).\n' "$latest" "$installed"
    [ "$mode" = upgrade ] || return 0
    [ -t 0 ] || stop "run --upgrade in a terminal to approve replacing the binary"
    from=$releases/download/v$latest
  elif [ -n "${ORCARGO_VERSION:-}" ]; then
    from=$releases/download/v${ORCARGO_VERSION#v}
  else
    from=$releases/latest/download
  fi

  case "$(uname -s)" in
    Linux) system=unknown-linux-gnu ;;
    Darwin) system=apple-darwin ;;
    *) stop "there is no program for $(uname -s); build it with cargo" ;;
  esac
  case "$(uname -m)" in
    x86_64 | amd64) processor=x86_64 ;;
    aarch64 | arm64) processor=aarch64 ;;
    *) stop "there is no program for a $(uname -m) processor; build it with cargo" ;;
  esac
  file=orcargo-$processor-$system.tar.gz

  work=$(mktemp -d)
  staged=
  lock=
  trap cleanup EXIT
  trap 'exit 1' HUP INT TERM
  echo "Getting $from/$file"
  get "$file"
  get SHA256SUMS

  wanted=$(awk -v file="$file" '$2 == file { print $1 }' "$work/SHA256SUMS")
  if command -v sha256sum >/dev/null; then sum=$(sha256sum "$work/$file"); else sum=$(shasum -a 256 "$work/$file"); fi
  [ -n "$wanted" ] && [ "${sum%% *}" = "$wanted" ] || stop "the checksum of $file is wrong; nothing was installed"

  tar -xzf "$work/$file" -C "$work" orcargo
  [ ! -L "$work/orcargo" ] && [ -f "$work/orcargo" ] || stop "the archive has no regular Orcargo binary"
  candidate=$("$work/orcargo" --version) || stop "the program does not start here; nothing was installed"
  if [ "$mode" = upgrade ]; then
    [ "$candidate" = "orcargo $latest" ] || stop "downloaded binary does not match the release tag"
    printf 'Replace %s/orcargo with %s? Type yes: ' "$folder" "$candidate"
    IFS= read -r answer && [ "$answer" = yes ] || stop "upgrade declined"
  fi
  mkdir -p "$folder"
  mkdir "$folder/.orcargo-install.lock" || stop "could not lock the installation directory"
  lock=$folder/.orcargo-install.lock
  if [ "$mode" = upgrade ]; then
    read_installed
    [ "$version" = "$installed" ] || stop "the installed version changed while checking; run again"
  fi
  [ ! -d "$folder/orcargo" ] || stop "the destination is a directory"
  staged=$(mktemp "$folder/.orcargo.XXXXXXXX")
  cp "$work/orcargo" "$staged"
  chmod 755 "$staged"
  mv -f "$staged" "$folder/orcargo"
  staged=
  echo "Installed $candidate in $folder"
  case ":$PATH:" in *":$folder:"*) ;; *) echo "Add $folder to your PATH to start it as orcargo." ;; esac
}

# However slow, a download may take its time; one where nothing arrives any more is given up.
get() {
  curl -fsSL --connect-timeout 20 --speed-limit 1 --speed-time 20 -o "$work/$1" "$from/$1" ||
    stop "could not get $1; nothing was installed. Try again"
}

read_installed() {
  target=$folder/orcargo
  [ ! -L "$target" ] && [ -f "$target" ] && [ -x "$target" ] ||
    stop "expected an executable file at $target; use its package manager for a managed link"
  version=$("$target" --version) || stop "could not read the installed version"
  case "$version" in
    "orcargo "*) version=${version#orcargo } ;;
    *) stop "the installed file did not report an Orcargo version" ;;
  esac
  stable_version "$version" || stop "the installed file must report a stable version like 0.6.0"
}

stable_version() {
  printf '%s\n' "$1" | awk 'NR != 1 || $0 !~ /^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$/ {bad=1} END {exit bad || NR != 1}'
}

newer() {
  awk -v latest="$1" -v installed="$2" 'BEGIN {
    split(latest, a, "."); split(installed, b, ".");
    for (i = 1; i <= 3; i++) {
      if (length(a[i]) != length(b[i])) exit !(length(a[i]) > length(b[i]));
      if (a[i] != b[i]) exit !(("v" a[i]) > ("v" b[i]));
    }
    exit 1;
  }'
}

cleanup() {
  if [ -n "$staged" ]; then rm -f "$staged"; fi
  if [ -n "$lock" ]; then rmdir "$lock"; fi
  rm -rf "$work"
}

stop() {
  echo "install: $*" >&2
  exit 1
}

main "$@"
