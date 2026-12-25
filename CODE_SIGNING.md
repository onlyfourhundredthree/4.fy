# Code signing policy

Rustify is an open-source desktop music client maintained by Davidonchik and licensed under [MIT](LICENSE). This policy covers Windows release artifacts.

Free code signing provided by SignPath.io, certificate by SignPath Foundation. Our application is currently pending approval; until it is approved, Windows release artifacts are published unsigned.

## Signed artifacts

- `Rustify-<version>-windows-x86_64.exe` — portable executable
- `Rustify-<version>-windows-x86_64-Setup.exe` — installer

Only artifacts built and packaged by the public GitHub Actions workflow in this repository on GitHub-hosted runners are submitted for signing. Local builds and builds from forks are not signed.

## Build and signing process

- Releases are built from this public repository on a version tag by `.github/workflows/release.yml`.
- The Windows job runs on a GitHub-hosted `windows-latest` runner, builds with `cargo build --locked --release --workspace`, and packages the artifacts with `scripts/package-windows.ps1`.
- The unsigned artifact is uploaded as a GitHub Actions artifact and submitted to SignPath.io through the official GitHub connector (`signpath/github-action-submit-signing-request`).
- The private signing key is held by SignPath in its HSM and never leaves SignPath. No private key or signing certificate is stored in this repository or in GitHub secrets.
- Every signing request is manually reviewed and approved by the maintainer in SignPath before the signed artifacts are published to GitHub Releases.

## Team and approvals

This is a single-maintainer project:

- Author, maintainer, reviewer and release approver: [Davidonchik](https://github.com/Davidonchik)

Pull requests from external contributors are reviewed by the maintainer before merging. The maintainer approves every release and every SignPath signing request.

## Privacy

Rustify does not include telemetry. Network connections, stored data and privacy details are described in the [Data and privacy](README.md#data-and-privacy) section of the README.
