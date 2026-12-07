# Publishing a release

1. On `main`, update the version in `Cargo.toml`, `Cargo.lock`, and
   `assets/Info.plist`. Increment `CFBundleVersion` in the plist as well.
2. Commit and push the release changes to `origin/main`. Tag that commit
   (for example, `git tag v0.1.4`), then push the tag with
   `git push origin v0.1.4`.

[The release workflow](../.github/workflows/release.yml) runs for `vX.Y.Z`
tags on the history of `main`. It runs the tests on a GitHub-hosted macOS
runner, cross-compiles the app for `arm64`, and only publishes `TinyVox.dmg`
if the binary contains no other architecture. The release title is the tag,
and the notes list the commits since the previous version tag on the
first-parent history. Edit the workflow to change the format for future releases.

If a tagged build fails before it publishes, the **Release macOS DMG**
workflow can be run manually from `main` for the same tag. This uses the
current workflow but builds the exact tagged commit, without moving the tag:

```sh
gh workflow run release.yml --ref main -f tag=v0.1.4
```

The runner signs the app with a self-signed identity in a temporary keychain;
local builds continue to use their existing signing identity.

The DMG is for Apple Silicon only and is not notarized; see the installation
instructions in the [README](../README.md).
