# Maintainers

- **Sean Shaffer** (GitHub: SeanShaffer88) — creator and sole maintainer: design, releases, issue triage, and final say on scope.

## Release process (summary)

1. Work lands on `main` through the gated CI (fmt + clippy `-D warnings` + full tests + tier lint).
2. A version is tagged `v{VERSION}` only with the maintainer's explicit confirmation.
3. The release workflow builds the gated tree for `x86_64-pc-windows-gnu`, packages the NSIS installer and the portable zip, writes `SHA256SUMS.txt`, and attaches all three to the GitHub release.
4. Published assets are re-downloaded and hash-checked against `SHA256SUMS.txt` before the release is called verified. Run `pwsh -File scripts/verify-release.ps1 -Tag v{VERSION}` from a machine with `gh` authenticated to this repository; the script downloads the exact two package assets and checksum manifest, then fails on a missing or mismatched checksum.
5. On a supported Windows 11 x64 machine, launch the installed application and the portable package independently. Confirm the window opens, Format JSON is selected by default, and a sample JSON document formats correctly. Record this human smoke-test result with the release notes; source-build and checksum success alone do not verify GUI startup.

See [GOVERNANCE.md](GOVERNANCE.md) for how decisions are made.
