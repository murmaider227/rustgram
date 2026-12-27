#!/usr/bin/env bash
# The last step of .github/workflows/release.yml: puts the files of dist/ into a DRAFT release of the tag.
# Needs TAG, VERSION, PRERELEASE (true or false), NOTES (path), REPO and GH_TOKEN.
# A second run for the same tag replaces the draft of the first one. A published release is never touched.
set -euo pipefail

files=(
  "dist/Rustgram-Setup-$VERSION-win-x64.exe"
  "dist/rustgram-$VERSION-win-x64-portable.zip"
  "dist/rustgram-$VERSION-win-x64.tupdate"
  "dist/rustgram-$VERSION-linux-x64.tar.gz"
  "dist/rustgram-$VERSION-linux-amd64.deb"
  dist/SHA256SUMS.txt
)
for file in "${files[@]}"; do
  [ -s "$file" ] || { echo "::error::$file is missing or empty"; exit 1; }
done

# The list has the drafts too. A failed request ends the script here instead of making a second release.
old=$(gh release list -R "$REPO" --limit 200 --json tagName,isDraft --jq ".[] | select(.tagName == \"$TAG\") | .isDraft")
case $old in
  "") ;;
  true) gh release delete "$TAG" -R "$REPO" --yes ;;
  *) echo "::error::$TAG is already published"; exit 1 ;;
esac

flags=(--draft --verify-tag --title "Rustgram $TAG" --notes-file "$NOTES")
if [ "$PRERELEASE" = true ]; then flags+=(--prerelease); fi
gh release create "$TAG" -R "$REPO" "${flags[@]}" "${files[@]}"
