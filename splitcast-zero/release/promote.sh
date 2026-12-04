#!/usr/bin/env bash
# Called only after release verification succeeds, with contents:write.
set -euo pipefail
tag=${GITHUB_REF_NAME#release/}
[[ "$tag" =~ ^splitcast-zero-v([0-9]+\.[0-9]+\.[0-9]+)$ ]] || { echo "Invalid release branch" >&2; exit 2; }
version=${BASH_REMATCH[1]}
actual=$(python3 -c 'import tomllib; print(tomllib.load(open("splitcast-zero/domains/capture/wayland/Cargo.toml","rb"))["package"]["version"])')
[[ "$version" == "$actual" ]] || { echo "Release version mismatch" >&2; exit 2; }
stable=$(gh api "repos/$GH_REPO/git/ref/heads/splitcast-zero-stable" --jq .object.sha)
# Enforce ancestry before publishing; a stale/concurrent run cannot regress stable.
git merge-base --is-ancestor "$stable" "$GITHUB_SHA"
stable_manifest=splitcast-zero/domains/capture/wayland/Cargo.toml
if ! git cat-file -e "$stable:$stable_manifest" 2>/dev/null; then stable_manifest=splitcast-zero/domains/capture/obs-native/Cargo.toml; fi
stable_version=$(git show "$stable:$stable_manifest" | python3 -c 'import tomllib,sys; print(tomllib.loads(sys.stdin.read())["package"]["version"])')
python3 - "$stable_version" "$version" "$stable" "$GITHUB_SHA" <<'PY'
import sys
old, new, old_sha, new_sha = sys.argv[1:]
v = lambda s: tuple(map(int, s.split(".")))
if not (v(new) > v(old) or (new == old and old_sha == new_sha)):
    raise SystemExit("Refusing non-increasing stable version")
PY
if ! gh release view "$tag" >/dev/null 2>&1; then
    gh release create "$tag" --target "$GITHUB_SHA" --title "Splitcast Zero $version" --notes-file splitcast-zero/RELEASE.md --latest=false
fi
# Also permit a retry after publication succeeded but promotion failed.
[[ "$(gh api "repos/$GH_REPO/git/ref/tags/$tag" --jq .object.type)" == commit ]]
[[ "$(gh api "repos/$GH_REPO/git/ref/tags/$tag" --jq .object.sha)" == "$GITHUB_SHA" ]]
[[ "$(gh release view "$tag" --json isDraft,isPrerelease --jq '.isDraft or .isPrerelease')" == false ]]
# Non-force server-side update; retain exact immutable tag as channel head.
gh api --method PATCH "repos/$GH_REPO/git/refs/heads/splitcast-zero-stable" -f sha="$GITHUB_SHA" -F force=false --jq .object.sha
[[ "$(gh api "repos/$GH_REPO/git/ref/heads/splitcast-zero-stable" --jq .object.sha)" == "$GITHUB_SHA" ]]
