#!/usr/bin/env bash
# Works out what the Release workflow publishes for a commit, and writes it to $GITHUB_OUTPUT
# (or prints it when run by hand). Run it from the root of a checkout that has every tag.
#
#   SHA    the commit to release (default: HEAD)
#   EVENT  what started the run: "push" (after the tests passed) or "workflow_dispatch" (by hand)
#
# Releases are tags vMAJOR.MINOR.PATCH. A push releases the next patch version when something
# that goes into the app changed since the last release. When `version` in Cargo.toml is newer
# than every release, it starts a new series and is released as it is. Nothing is committed back.
set -euo pipefail

sha=$(git rev-parse "${SHA:-HEAD}^{commit}")
event=${EVENT:-push}

base=$(sed -n 's/^version = "\([^"]*\)".*/\1/p' Cargo.toml | head -n 1 | tr -d '\r')
if ! [[ $base =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "::error::version in Cargo.toml must look like 0.2.0, not '$base'"
  exit 1
fi

releases() { grep -E '^v[0-9]+\.[0-9]+\.[0-9]+$' | sort -V || true; }
tags=$(git tag -l 'v*' | releases)
latest=$(printf '%s\n' "$tags" | tail -n 1)
here=$(git tag -l --points-at "$sha" 'v*' | releases | tail -n 1)

# What goes into the app: everything but the docs, the scripts, the workflows, the gallery
# themes and the page of Jam invites (site/). Themes that are built into the app are found from
# the code that embeds them.
app_changed() {
  local embedded changed
  embedded=$(grep -rhoE 'include_(str|bytes)!\("[./]*themes/[^"]+' crates | sed -E 's/^[^"]*"(\.\.\/)*//' | sort -u || true)
  # All the names are read before the look at them. `| grep -q .` stopped at the first one, which
  # ended the git that was still writing, and with pipefail that counted as nothing changed.
  changed=$(
    git diff --name-only "$1" "$sha" -- . \
      ':(exclude)README.md' ':(exclude)CONTRIBUTING.md' ':(exclude)FOURIFY.md' ':(exclude)LICENSE' \
      ':(exclude).gitignore' ':(exclude).gitattributes' ':(exclude)skills-lock.json' \
      ':(exclude).github' ':(exclude).agents' ':(exclude).claude' ':(exclude)scripts' ':(exclude)themes' ':(exclude)site'
    if [ -n "$embedded" ]; then
      # shellcheck disable=SC2086 # one path per word
      git diff --name-only "$1" "$sha" -- $embedded
    fi
  )
  [ -n "$changed" ]
}

needed=false
if [ -n "$here" ]; then
  # This commit is released already. By hand, publish that release again.
  version=${here#v}
  previous=$(printf '%s\n' "$tags" | grep -B 1 -x "$here" | head -n 1)
  [ "$previous" = "$here" ] && previous=
  if [ "$event" = workflow_dispatch ]; then
    needed=true
    echo "$here is this commit; publishing it again."
  else
    echo "$here is this commit already; nothing to do."
  fi
else
  previous=$latest
  if [ -n "$latest" ] && git merge-base --is-ancestor "$sha" "$latest"; then
    # A run that finished after the one for a newer commit.
    echo "$latest already has this commit; nothing to do."
  elif [ -z "$latest" ] || [ "$event" = workflow_dispatch ] || app_changed "$latest"; then
    needed=true
  else
    echo "Nothing in the app changed since $latest; nothing to do."
  fi
  if [ -z "$latest" ]; then
    version=$base
  else
    last=${latest#v}
    if [ "$base" != "$last" ] && [ "$(printf '%s\n%s\n' "$base" "$last" | sort -V | tail -n 1)" = "$base" ]; then
      version=$base
    else
      IFS=. read -r major minor patch <<< "$last"
      version="$major.$minor.$((patch + 1))"
    fi
  fi
fi

# A series starts with the version in Cargo.toml, and carries RELEASE_NOTES.md.
series=false
[ "$version" = "$base" ] && series=true
if [ "$needed" = true ]; then
  echo "Releasing $version (series: $series, previous: ${previous:-none})."
fi

{
  echo "sha=$sha"
  echo "base=$base"
  echo "version=$version"
  echo "previous=$previous"
  echo "series=$series"
  echo "needed=$needed"
} | if [ -n "${GITHUB_OUTPUT:-}" ]; then cat >> "$GITHUB_OUTPUT"; else cat; fi
