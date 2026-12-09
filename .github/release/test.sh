#!/usr/bin/env bash
# Exercise the release checks against a disposable crate and synthetic registry.
set -euo pipefail
repo=$(pwd)
fixture=$(mktemp -d)
trap 'rm -rf "$fixture"' EXIT
cd "$fixture"
mkdir -p src bin .github/release
cat > Cargo.toml <<'TOML'
[package]
name = "harn"
version = "1.0.0"
edition = "2021"
[workspace]
TOML
echo 'fn main() {}' > src/main.rs
cargo generate-lockfile --offline
cp Cargo.toml original.toml
cp Cargo.lock original.lock
for bad in 1.0 1..0 1.00.0 1.0.0-rc.1; do
  if "$repo/.version-hook.sh" "$bad" >/dev/null 2>&1; then exit 1; fi
done
echo 'invalid Rust' > src/main.rs
if "$repo/.version-hook.sh" 1.2.3 >/dev/null 2>&1; then exit 1; fi
cmp original.toml Cargo.toml
cmp original.lock Cargo.lock
echo 'fn main() {}' > src/main.rs
HARN_REGISTRY_POLICY=required "$repo/.version-hook.sh" 1.2.3
cargo check --quiet --locked --offline

# Use the actual workflow commands. Stub only GitHub's checkout and the registry.
ruby -ryaml -e '
  workflows = ARGV[0]
  Dir["#{workflows}/*.yml"].each do |f|
    YAML.load_file(f).fetch("jobs").each_value do |job|
      job.fetch("permissions")
      job.fetch("steps", []).each do |s|
        next unless s["uses"]
        abort "unpinned action in #{f}" unless s["uses"].match?(/@[0-9a-f]{40}$/)
      end
    end
  end
  jobs=YAML.load_file("#{workflows}/release.yml").fetch("jobs")
  build=jobs.fetch("build").fetch("steps").find { |s| s.fetch("uses","").start_with?("actions/checkout@") }
  abort "build must use validated SHA" unless build.fetch("with").fetch("ref") == %q{${{ needs.validate-version.outputs.sha }}}
  puts jobs.fetch("validate-version").fetch("steps").find { |s| s["id"]=="match" }.fetch("run")
' "$repo/.github/workflows" > verify.sh
export GITHUB_OUTPUT="$fixture/outputs" RELEASE_TAG=v1.2.3
export PREPARED_SHA=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
cat > bin/git <<'GIT'
#!/bin/sh
test "$*" = "rev-parse HEAD" && echo aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
GIT
cat > bin/curl <<'CURL'
#!/bin/sh
test "${REGISTRY_PRESENT:-0}" = 1 || exit 22
echo '{"version":{"crate":"harn","num":"1.2.3"}}'
CURL
chmod +x bin/git bin/curl
export PATH="$fixture/bin:$PATH"
if bash -euo pipefail verify.sh; then exit 1; fi
REGISTRY_PRESENT=1 bash -euo pipefail verify.sh
echo binary-only > .github/release/registry-policy
bash -euo pipefail verify.sh
if PREPARED_SHA=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb bash -euo pipefail verify.sh; then exit 1; fi
if RELEASE_TAG=v0.0.1 bash -euo pipefail verify.sh; then exit 1; fi

# Exercise the publish job's final remote-ref check, including annotated tags.
ruby -ryaml -e '
  steps=YAML.load_file(ARGV[0]).fetch("jobs").fetch("publish").fetch("steps")
  puts steps.find { |s| s["name"]=="Recheck remote tag before publishing" }.fetch("run")
' "$repo/.github/workflows/release.yml" > remote.sh
export GITHUB_REPOSITORY=owner/harn EXPECTED="$PREPARED_SHA"
cat > bin/gh <<'GH'
#!/bin/sh
case "$2" in
  repos/owner/harn/git/ref/tags/v1.2.3)
    if [ "${ANNOTATED:-0}" = 1 ]; then
      echo '{"object":{"type":"tag","sha":"annotation"}}'
      exit
    fi ;;
  repos/owner/harn/git/tags/annotation) ;;
  *) exit 1 ;;
esac
printf '{"object":{"type":"commit","sha":"%s"}}\n' "${REMOTE_SHA:-$EXPECTED}"
GH
chmod +x bin/gh
bash -euo pipefail remote.sh
ANNOTATED=1 bash -euo pipefail remote.sh
if REMOTE_SHA=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb bash -euo pipefail remote.sh; then exit 1; fi
