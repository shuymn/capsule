---
status: accepted
---

# Promote the reviewed Release PR head SHA

Tag releases from the merged Release PR's reviewed head commit (`v{version}` → `candidate_sha`) rather than tagging `main` HEAD directly or squash-merging the Release PR:

- Tagging `main` HEAD directly lets commits merged between Release PR validation and tag creation slip into the release unreviewed.
- Squash or rebase merges rewrite the commit SHA, breaking cryptographic/CI identity between the reviewed PR head and the commits reachable on `main`.

Requiring a merge commit preserves `candidate_sha` in `main`'s ancestry so promotion can verify reachability and tag that exact tree immutably, while binary archives, Nix cache pushes, and Homebrew updates consume the immutable tag/release independently ([releasing.md](../releasing.md)).
