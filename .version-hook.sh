#!/bin/sh
# Called by semantic-release to prepare the manifest and lockfile together.
set -eu
version=${1:?missing release version}
if ! awk -v v="$version" 'BEGIN { exit !(v ~ /^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$/) }'; then
  echo "invalid stable version" >&2
  exit 2
fi
stage=$(mktemp -d .harn-release.XXXXXX)
cp -p Cargo.toml Cargo.lock "$stage/"
restore() {
  rc=$?
  if [ "$rc" -ne 0 ]; then
    mv "$stage/Cargo.toml" Cargo.toml
    mv "$stage/Cargo.lock" Cargo.lock
  fi
  rm -rf "$stage"
  exit "$rc"
}
trap restore EXIT
trap 'exit 1' HUP INT TERM
awk -v v="$version" '
  /^\[package\]$/ {pkg=1}
  pkg && !done && /^version = "/ {print "version = \"" v "\""; done=1; next}
  { print }
  END { if (!done) exit 2 }
' Cargo.toml > "$stage/manifest"
mv "$stage/manifest" Cargo.toml
cargo check --quiet
awk -v v="$version" '
  /^name = "harn"$/ {pkg=1; next}
  pkg {exit !($0 == "version = \"" v "\"")}
  END {if (!pkg) exit 2}
' Cargo.lock
printf '%s\n' "${HARN_REGISTRY_POLICY:-required}" > "$stage/policy"
mv "$stage/policy" .github/release/registry-policy
