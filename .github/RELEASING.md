# Releasing myPal

Versions are `x.y.z`:

| Part | Meaning | Example |
|------|---------|---------|
| `x` | full release | 1.4.2 -> 2.0.0 |
| `y` | major feature or change | 1.4.2 -> 1.5.0 |
| `z` | bug fix or minor improvement | 1.4.2 -> 1.4.3 |

## How a release happens

1. Open a pull request to `main`. Put a label on it:
   - `release:x` for a full release,
   - `release:y` for a major feature or change,
   - no label for a fix or minor improvement,
   - `no-release` for a change that ships nothing (docs, CI): no tag.
2. Merge it. The `tag` workflow reads the label, takes the highest `vX.Y.Z` tag, makes the next one
   on the merge commit, and starts `package` on it.
3. `package` stamps the tag's version into `Cargo.toml`, `crates/*/Cargo.toml` and `tauri.conf.json`
   (`scripts/stamp-version.sh`), builds the macOS and Windows installers, tests them, and publishes
   them on a GitHub release. No version commit is needed; the version files on `main` can lag behind.

If `package` fails after the tag exists, fix the cause and run `package` again from the Actions tab,
choosing the tag as the branch. Do not delete the tag.

A tag pushed by hand (`git tag v1.2.3 && git push origin v1.2.3`) also starts `package`.

## Notes

- A tag made by a workflow with `GITHUB_TOKEN` starts no other workflow, so `tag` starts `package` itself.
- The first label of a kind has to exist: `release:x`, `release:y` and `no-release`.
- `.github/tools/next-version.sh --test` checks the version arithmetic.
