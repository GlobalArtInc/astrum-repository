#!/usr/bin/env bash
set -euo pipefail

if [ "$#" -lt 1 ] || [ "$#" -gt 2 ] || [ -z "$1" ]; then
  echo "usage: release-notes.sh <new-tag> [previous-tag]" >&2
  exit 2
fi

new_tag="$1"
previous_tag="${2:-}"
repo_url="https://github.com/GlobalArtInc/astrum-repository"

git rev-parse --verify --quiet "${new_tag}^{commit}" >/dev/null || {
  echo "unknown tag: ${new_tag}" >&2
  exit 1
}

if [ -n "$previous_tag" ]; then
  git rev-parse --verify --quiet "${previous_tag}^{commit}" >/dev/null || {
    echo "unknown tag: ${previous_tag}" >&2
    exit 1
  }
  range="${previous_tag}..${new_tag}"
  changelog_url="${repo_url}/compare/${previous_tag}...${new_tag}"
else
  range="${new_tag}"
  changelog_url="${repo_url}/commits/${new_tag}"
fi

subjects=()
while IFS= read -r line; do
  subjects+=("$line")
done < <(git log --no-merges --format='%s' "$range")

pattern='^([A-Za-z]+)(\(([^)]*)\))?(!)?:[[:space:]]*(.+)$'

section_of() {
  case "$1" in
    feat) echo 0 ;;
    fix) echo 1 ;;
    perf) echo 2 ;;
    refactor) echo 3 ;;
    docs) echo 4 ;;
    test) echo 5 ;;
    build | ci) echo 6 ;;
    *) echo 7 ;;
  esac
}

titles=("Features" "Fixes" "Performance" "Refactoring" "Documentation" "Tests" "Build and CI" "Maintenance")

kinds=()
items=()
for subject in "${subjects[@]+"${subjects[@]}"}"; do
  [ -n "$subject" ] || continue
  if [[ $subject =~ $pattern ]]; then
    type="$(printf '%s' "${BASH_REMATCH[1]}" | tr '[:upper:]' '[:lower:]')"
    scope="${BASH_REMATCH[3]}"
    summary="${BASH_REMATCH[5]}"
    if [ -n "$scope" ]; then
      item="- ${scope}: ${summary}"
    else
      item="- ${summary}"
    fi
    kinds+=("$(section_of "$type")")
  else
    item="- ${subject}"
    kinds+=(7)
  fi
  items+=("$item")
done

if [ "${#items[@]}" -eq 0 ]; then
  echo "No changes."
else
  first=1
  for index in 0 1 2 3 4 5 6 7; do
    body=""
    for i in "${!items[@]}"; do
      if [ "${kinds[$i]}" = "$index" ]; then
        body+="${items[$i]}"$'\n'
      fi
    done
    [ -n "$body" ] || continue
    if [ "$first" -eq 0 ]; then
      echo
    fi
    first=0
    echo "## ${titles[$index]}"
    echo
    printf '%s' "$body"
  done
fi

echo
echo "**Full changelog**: ${changelog_url}"
