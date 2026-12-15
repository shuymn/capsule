# Release workflow

Releases separate candidate generation from tag promotion so the exact commit reviewed in CI is the commit that gets tagged and distributed.

## Promotion flow and non-obvious constraints

1. **Generate candidate**: Dispatch [Release PR](../.github/workflows/release-pr.yml) (`patch`, `minor`, or `major`). [candidate.sh](../scripts/release/candidate.sh) bumps `[workspace.package].version`, syncs `Cargo.lock`, and prepends [crates/cli/CHANGELOG.md](../crates/cli/CHANGELOG.md); [propose.sh](../scripts/release/propose.sh) verifies commit signature and compare-and-swaps `release/vX.Y.Z` without creating tags.
2. **Merge with a merge commit**: Review the PR, wait for CI, and merge using a **merge commit** (never squash or rebase). [Release Promote](../.github/workflows/release-promote.yml) checks out the PR's reviewed head SHA and verifies that exact SHA is an ancestor of `main`—squash or rebase rewrites the SHA and aborts promotion, while tagging `main` HEAD directly could include unreviewed commits merged afterward.
3. **Promote to immutable tag**: Dispatch [Release Promote](../.github/workflows/release-promote.yml) with the merged PR number. It runs [check.sh](../scripts/release/check.sh) (`mise run release:check`) before minting write credentials, then pushes `vX.Y.Z` using **GitHub App credentials** (pushes made with the default `GITHUB_TOKEN` do not trigger downstream tag workflows).
4. **Build and fan out**: Pushing `vX.Y.Z` triggers [Release](../.github/workflows/release.yml) (archives, `.sha256` checksums, artifact attestations, and atomic GitHub Release publication) and [Release Nix Cache](../.github/workflows/release-nix.yml) independently. Maltmill updates the Homebrew tap asynchronously once the GitHub Release is published.

## Distribution contract

Maltmill and downstream installers depend on these exact asset names (each containing the `capsule` binary at the archive root, paired with `<name>.sha256`):

- `capsule-vX.Y.Z-darwin-arm64.tar.gz`
- `capsule-vX.Y.Z-linux-amd64.tar.gz`
- `capsule-vX.Y.Z-linux-arm64.tar.gz`

## Failure recovery

- **Before merge**: Re-dispatch `Release PR` with the desired increment.
- **Promotion interrupted before tag push**: Re-dispatch `Release Promote` with the same PR number (an existing `vX.Y.Z` pointing to the same candidate SHA is treated as idempotent success).
- **Tag conflict (`vX.Y.Z` points to another SHA) or broken published GitHub Release**: Never move a tag or mutate a published release; prepare and promote a new patch version instead.
- **Draft/unpublished `Release` or `Release Nix Cache` failure**: Re-run the failed workflow directly against the immutable tag.
