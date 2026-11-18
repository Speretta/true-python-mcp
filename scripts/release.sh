#!/usr/bin/env bash
# Create a release from the commits since the last tag.
#
# The version bump is derived from the commit messages:
#   default                        -> patch (0.1.0 -> 0.1.1)
#   footer "Bump: minor"           -> minor (0.1.x -> 0.2.0)
#   breaking change ("type!:" in the subject, or a "BREAKING CHANGE:" or
#   "Bump: major" footer)          -> major (asks first while below 1.0)
#
# Steps: bump the version in Cargo.toml and Cargo.lock, publish the pending
# `## [Unreleased]` section (renamed in place at its current position) or
# insert a new section at the top of CHANGELOG.md, commit as
# "chore(release): vX.Y.Z" and add an annotated tag. The current Cargo.toml
# version must already carry its matching vX.Y.Z tag: without it the range
# would silently include commits that are already released.
#
# Message parsing uses only bash builtins (case patterns and parameter
# expansion) - no regex tools, no character ranges - so it is fast and no
# locale can change what it detects.
#
# Usage: scripts/release.sh [--dry-run]
set -euo pipefail
export LC_ALL=C
cd "$(dirname "$0")/.."

dry_run=false
if [ "${1:-}" = "--dry-run" ]; then
    dry_run=true
fi

# Current version: the first exact `version = "x.y.z"` line of Cargo.toml.
current=""
while IFS= read -r line || [ -n "$line" ]; do
    case "$line" in
        'version = "'*'"')
            current="${line#version = \"}"
            current="${current%\"}"
            break
            ;;
    esac
done <Cargo.toml
if [ -z "$current" ]; then
    echo "release: cannot find a version line in Cargo.toml" >&2
    exit 1
fi

last_tag="$(git describe --tags --abbrev=0 2>/dev/null || true)"
if [ -n "$last_tag" ]; then
    # The released version and the last tag must agree. When the current
    # Cargo.toml version is not tagged, the range silently includes commits
    # that are already released under it (the v0.3.3 case before this check:
    # `--dry-run` proposed v1.0.0 from the v0.3.2 range).
    if ! git rev-parse -q --verify "refs/tags/v$current" >/dev/null; then
        echo "release: Cargo.toml is $current but tag v$current does not exist." >&2
        echo "release: the range from $last_tag would include commits already released under v$current." >&2
        echo "release: tag the commit whose Cargo.toml is $current as v$current, then retry." >&2
        exit 1
    fi
    range="$last_tag..HEAD"
    if [ -z "$(git rev-list "$range")" ]; then
        echo "release: no commits since $last_tag, nothing to do" >&2
        exit 1
    fi
else
    # First release: the version already in Cargo.toml is the release.
    range="HEAD"
fi

# Walk the subjects: split each into type and description, group them for
# the changelog, and treat a "!" before ": " as a breaking change.
bump=patch
added=()
fixed=()
other=()
while IFS= read -r subject || [ -n "$subject" ]; do
    if [ -z "$subject" ]; then
        continue
    fi
    case "$subject" in
        *": "*) ;;
        *)
            other+=("- $subject")
            continue
            ;;
    esac
    prefix="${subject%%: *}"
    rest="${subject#*: }"
    case "$prefix" in
        *!)
            bump=major
            prefix="${prefix%!}"
            ;;
    esac
    case "$prefix" in
        *"("*")") prefix="${prefix%%(*}" ;;
    esac
    case "$prefix" in
        feat) added+=("- $rest") ;;
        fix) fixed+=("- $rest") ;;
        refactor | perf | docs | test | build | ci | chore) other+=("- $rest") ;;
        *) other+=("- $subject") ;;
    esac
done <<<"$(git log --format=%s "$range")"

# Walk the message bodies for the bump footers.
while IFS= read -r line || [ -n "$line" ]; do
    case "$line" in
        "BREAKING CHANGE:"* | "Bump: major") bump=major ;;
        "Bump: minor")
            if [ "$bump" = patch ]; then
                bump=minor
            fi
            ;;
    esac
done <<<"$(git log --format=%b "$range")"

IFS=. read -r major minor patch <<<"$current"
if [ -z "$last_tag" ]; then
    next="$current"
else
    case "$bump" in
        major) next="$((major + 1)).0.0" ;;
        minor) next="$major.$((minor + 1)).0" ;;
        patch) next="$major.$minor.$((patch + 1))" ;;
    esac
fi

echo "release: $current -> v$next ($bump)"
if $dry_run; then
    while IFS= read -r line || [ -n "$line" ]; do
        echo "  $line"
    done <<<"$(git log --oneline "$range")"
    exit 0
fi

if [ "$bump" = major ] && [ "$major" -eq 0 ]; then
    read -r -p "release: breaking change below 1.0 becomes v$next, continue? [y/N] " answer
    if [ "$answer" != y ]; then
        echo "release: aborted" >&2
        exit 1
    fi
fi

# Build the changelog section: subjects grouped by commit type.
today="$(date +%Y-%m-%d)"
section=("## [$next] - $today" "")
if [ "${#added[@]}" -gt 0 ]; then
    section+=("### Added" "" "${added[@]}" "")
fi
if [ "${#fixed[@]}" -gt 0 ]; then
    section+=("### Fixed" "" "${fixed[@]}" "")
fi
if [ "${#other[@]}" -gt 0 ]; then
    section+=("### Changed" "" "${other[@]}" "")
fi

if [ ! -f CHANGELOG.md ]; then
    {
        echo "# Changelog"
        echo
        echo "Notable changes to this project, newest first."
        echo "Sections are generated by scripts/release.sh from the commit log."
        echo
        printf '%s\n' "${section[@]}"
    } >CHANGELOG.md
else
    # A pending `## [Unreleased]` block is published in place: its heading is
    # renamed to the new version and the generated commit groups are appended
    # to its body, so a manual note is never left below the released section.
    # Without such a block, insert a fresh section above the first `## [`
    # heading.
    lines=()
    while IFS= read -r line || [ -n "$line" ]; do
        lines+=("$line")
    done <CHANGELOG.md
    count=${#lines[@]}
    first=-1
    for ((i = 0; i < count; i++)); do
        case "${lines[$i]}" in
            "## ["*)
                first=$i
                break
                ;;
        esac
    done
    if [ "$first" -ge 0 ] && [ "${lines[$first]}" = "## [Unreleased]" ]; then
        # The block runs to the next `## [` heading (or the end), minus its
        # trailing blank lines and leading blank lines.
        end=$count
        for ((i = first + 1; i < count; i++)); do
            case "${lines[$i]}" in
                "## ["*)
                    end=$i
                    break
                    ;;
            esac
        done
        body_end=$end
        while [ "$body_end" -gt "$((first + 1))" ] && [ -z "${lines[$((body_end - 1))]}" ]; do
            body_end=$((body_end - 1))
        done
        body_start=$((first + 1))
        while [ "$body_start" -lt "$body_end" ] && [ -z "${lines[$body_start]}" ]; do
            body_start=$((body_start + 1))
        done
        generated=("${section[@]:2}")
        gen_count=${#generated[@]}
        while [ "$gen_count" -gt 0 ] && [ -z "${generated[$((gen_count - 1))]}" ]; do
            gen_count=$((gen_count - 1))
        done
        out=()
        for ((i = 0; i < first; i++)); do
            out+=("${lines[$i]}")
        done
        out+=("## [$next] - $today" "")
        for ((i = body_start; i < body_end; i++)); do
            out+=("${lines[$i]}")
        done
        if [ "$gen_count" -gt 0 ]; then
            out+=("")
            for ((i = 0; i < gen_count; i++)); do
                out+=("${generated[$i]}")
            done
        fi
        out+=("")
        for ((i = end; i < count; i++)); do
            out+=("${lines[$i]}")
        done
        printf '%s\n' "${out[@]}" >CHANGELOG.md
    else
        # Insert the full section above the first "## [" heading.
        out=()
        inserted=false
        while IFS= read -r line || [ -n "$line" ]; do
            if ! $inserted; then
                case "$line" in
                    "## ["*)
                        out+=("${section[@]}")
                        inserted=true
                        ;;
                esac
            fi
            out+=("$line")
        done <CHANGELOG.md
        if ! $inserted; then
            out+=("" "${section[@]}")
        fi
        printf '%s\n' "${out[@]}" >CHANGELOG.md
    fi
fi

# Swap the exact version line in Cargo.toml (no pattern matching).
version_old="version = \"$current\""
version_new="version = \"$next\""
out=()
replaced=false
while IFS= read -r line || [ -n "$line" ]; do
    if ! $replaced && [ "$line" = "$version_old" ]; then
        line="$version_new"
        replaced=true
    fi
    out+=("$line")
done <Cargo.toml
if ! $replaced; then
    echo "release: version line vanished from Cargo.toml while editing" >&2
    exit 1
fi
printf '%s\n' "${out[@]}" >Cargo.toml

cargo metadata --format-version 1 >/dev/null # refresh Cargo.lock

git add Cargo.toml Cargo.lock CHANGELOG.md
git commit -m "chore(release): v$next"
git tag -a "v$next" -m "v$next"
echo "release: committed and tagged v$next"
