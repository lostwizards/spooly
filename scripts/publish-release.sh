#!/bin/sh
# Publishes a release to the release repository (remote "public", lostwizards/spooly) as ONE
# squashed commit: the files of the release, never the development history of spooly-dev.
#
#   scripts/publish-release.sh            # publishes main, version from Cargo.toml
#   scripts/publish-release.sh <ref>      # publishes another commit or tag of spooly-dev
#
# Paths listed in .publicignore (one per line, # for comments) are left out of the release.
# The script shows what changes since the last release and asks before pushing anything.
set -eu
cd "$(dirname "$0")/.."

REF=${1:-main}
REMOTE=public

if ! git remote get-url "$REMOTE" >/dev/null 2>&1; then
    echo "No \"$REMOTE\" remote. Add it with:"
    echo "  git remote add $REMOTE https://github.com/lostwizards/spooly.git"
    exit 1
fi
if [ -n "$(git status --porcelain)" ]; then
    echo "The working tree has uncommitted changes: commit them first, so the release is what you tested."
    exit 1
fi
git rev-parse --verify --quiet "$REF^{commit}" >/dev/null || { echo "Unknown ref: $REF"; exit 1; }

VERSION=$(git show "$REF:Cargo.toml" | sed -n 's/^version = "\(.*\)"/\1/p' | head -n 1)
TAG="v$VERSION"
SOURCE=$(git rev-parse --short "$REF")

git fetch --quiet --tags "$REMOTE" 2>/dev/null || true
if git ls-remote --exit-code --tags "$REMOTE" "refs/tags/$TAG" >/dev/null 2>&1; then
    echo "$TAG is already published: bump the version in Cargo.toml first."
    exit 1
fi

WORK=$(mktemp -d)
trap 'git worktree remove --force "$WORK" >/dev/null 2>&1 || true; rm -rf "$WORK"' EXIT

# Start from the last release, or from nothing for the first one.
if git ls-remote --exit-code --heads "$REMOTE" main >/dev/null 2>&1; then
    git fetch --quiet "$REMOTE" main
    git worktree add --quiet --detach "$WORK" "$REMOTE/main"
    FIRST=no
else
    git worktree add --quiet --detach "$WORK"
    git -C "$WORK" checkout --quiet --orphan release-snapshot
    FIRST=yes
fi

# Replace the whole tree with the release's files (tracked files only: nothing ignored or local).
git -C "$WORK" rm -r --quiet --force --ignore-unmatch . >/dev/null
git archive "$REF" | tar -x -C "$WORK"
if [ -f "$WORK/.publicignore" ]; then
    grep -v '^[[:space:]]*#' "$WORK/.publicignore" | grep -v '^[[:space:]]*$' | while IFS= read -r path; do
        rm -rf "${WORK:?}/$path"
    done
    rm -f "$WORK/.publicignore"
fi
git -C "$WORK" add -A

if git -C "$WORK" diff --cached --quiet && [ "$FIRST" = no ]; then
    echo "Nothing changed since the last release."
    exit 0
fi

echo
echo "Release $TAG from spooly-dev $SOURCE -> $(git remote get-url "$REMOTE")"
if [ "$FIRST" = yes ]; then
    echo "First release: $(git -C "$WORK" diff --cached --name-only | wc -l | tr -d ' ') files."
else
    git -C "$WORK" diff --cached --stat | tail -n 25
fi
echo
printf "Publish it? [y/N] "
read -r answer
[ "$answer" = y ] || [ "$answer" = Y ] || { echo "Nothing pushed."; exit 0; }

git -C "$WORK" commit --quiet -m "Spooly $VERSION"
git -C "$WORK" tag "$TAG"
# Branch first, tag after: the tag push is what starts the Release workflow, which has to be
# known to GitHub by then.
git -C "$WORK" push --quiet "$REMOTE" HEAD:refs/heads/main
git -C "$WORK" push --quiet "$REMOTE" "refs/tags/$TAG"
echo "Published $TAG."
