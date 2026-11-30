# Zero release channel

Consumers use github:tenzyu/splitcast/splitcast-zero-stable and lock the source
revision. The stable ref is an exact published release commit; no development
commits or prereleases belong on it. The initial channel head is v0.1.2.

Future release branches must include the release pipeline from
release/splitcast-zero-next (or a later stable release which already includes it).
Prepare the versioned packages, local Cargo.lock package version and release
notes, then push release/splitcast-zero-vX.Y.Z. The workflow runs tests and
builds before publication; only a versioned release branch can publish.
The next branch itself is verification-only. Promotion requires an increasing
version, fast-forward ancestry, a non-draft/non-prerelease release, and an exact
lightweight tag target. Never force-update stable. A failed promotion can be
retried on the same commit without changing the existing release.
Do not merge the Zero release track into the Splitcast product solely for distribution.

This is a release-maintainer operation; consumer configuration never needs a
version edit. Consumer NixOS builds and physical validation remain separate.
