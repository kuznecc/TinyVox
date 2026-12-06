# Publishing a release

1. On `main`, update the version in `Cargo.toml`, `Cargo.lock`, and
   `assets/Info.plist`. Increment `CFBundleVersion` in the plist as well.
2. Commit and push the release changes to `origin/main`. Tag that commit
   (for example, `git tag v0.1.4`), then push the tag with
   `git push origin v0.1.4`.

[The release workflow](../.github/workflows/release.yml) runs for `vX.Y.Z`
tags on the history of `main`. It tests and builds `TinyVox.dmg` on a
GitHub-hosted Apple Silicon Mac and publishes it as the latest release. The
release title is the tag, and the notes list the commits since the previous
version tag on the first-parent history. Edit the workflow to change the
format for future releases.

The DMG is for Apple Silicon only and is not notarized; see the installation
instructions in the [README](../README.md).
