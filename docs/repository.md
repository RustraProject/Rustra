# Repository checks

This repository is a development preview. The source code and examples are available under [MIT](../LICENSE-MIT) or [Apache-2.0](../LICENSE-APACHE). The workspace and standalone fixtures set `publish = false`. Creating a GitHub repository does not publish to crates.io. The phase plan, design records and verification evidence are engineering documentation. Personal session reports, the original project prompt, credentials and local build artifacts stay outside the GitHub file set. Keep a separate private backup of local-only records.

The [compiler baseline decision](adr/0011-rust-baseline.md) explains the Rust 1.88 requirement and how to verify it.

## Before sharing a snapshot

Run these checks at the repository root with Git, Python 3.11+, stable Rust, Clippy, rustfmt and the specified minimum Rust toolchain. The [contributing guide](../CONTRIBUTING.md) covers the Docker-backed service checks.

```sh
python -B tools/repository.py
cargo xtask verify
cargo +1.88.0 test --locked --workspace --all-features
actionlint .github/workflows/verify.yml
npm audit --prefix tools/clients --ignore-scripts --package-lock-only
cargo deny --locked --all-features check licenses sources
cargo deny --locked --all-features check advisories
```

Repeat the dependency checks for each fixture using `--manifest-path fixtures/<name>/Cargo.toml --config deny.toml` before `check`. The [policy](../deny.toml) lists the accepted license identifiers and sources. A license present only in the full workspace may generate an unused-allowance warning for smaller consumers. Review the report for the exact revision and preserve failing results. An advisory count is a count of matched package records, not an assessment of how many issues affect a running application.

Review the staged diff and Git author metadata before creating the first commit. Scan a clean checkout and its history with `gitleaks dir --redact .` and `gitleaks git --redact --log-opts="--all" .`. Keep reports outside the checkout. Verify that only intended source files are present, that check results apply to the exact tree to be shared and that no private notes or generated credentials were staged. The repository script checks file selection, links, manifest settings and action pins. It does not replace secret detection.

## Outstanding dependency findings

The local G01 scan on 2026-12-21 reduced 17 workspace advisories to three. These findings remain visible in the advisory check. Treat them as open before making a public release.

| Advisory | Dependency path and follow-up |
| --- | --- |
| [RUSTSEC-2023-0071](https://rustsec.org/advisories/RUSTSEC-2023-0071.html) | `rsa 0.9.10` is selected by SQLx MySQL and OpenID Connect. Their constraints still select 0.9. Track upstream support for 0.10 or later and rerun authentication and database tests before changing providers. |
| [RUSTSEC-2026-0459](https://rustsec.org/advisories/RUSTSEC-2026-0459.html) | SQLx SQLite selects `libsqlite3-sys 0.30.1`. Its version constraint excludes the fixed 0.39 series. Use only disposable, trusted database files for these examples. Revisit SQLx, Diesel and SeaORM together and rerun the file and migration checks. |
| [RUSTSEC-2026-0543](https://rustsec.org/advisories/RUSTSEC-2026-0543.html) | The `chrono` maintenance advisory has no patched version in the database. Review replacement options with the Kafka driver and transitive consumers. |

## Continuous integration

The [verification workflow](../.github/workflows/verify.yml) runs on pushes, pull requests and manual dispatches. A push to a branch under `dependabot/` is excluded because the corresponding pull request already exercises the suite. Tag pushes still run. The workflow has read-only access to repository contents and disables checkout credential persistence. Hosted builds omit dev and test debug symbols and incremental state. Debug assertions and the tests themselves remain enabled.

To check the default branch independently of proposed dependency changes, select **Workspace verification** under **Actions**, choose **Run workflow** and select `main`. Compare the run's head SHA with the revision under review. Inspect failed steps before retrying. A failure on a dependency branch can involve a different manifest or lockfile from the one on `main`.

The stable matrix runs on Ubuntu, Windows and macOS. Its default macOS runner is `macos-26-intel` because GitHub reported that no hosted Arm64 runner could acquire a verification job. For native Arm64 testing, enable **Run the macOS checks on Apple silicon** in the manual dispatch. This selects `macos-latest` for the same verification commands. A job that never acquired a runner provides no test result. Check the [hosted runner labels](https://docs.github.com/en/actions/reference/runners/github-hosted-runners) when changing the matrix.

[Dependabot](../.github/dependabot.yml) checks Cargo, Actions and the npm dependencies for client testing and documentation. Scheduled Cargo updates use [lockfile-only versioning](https://docs.github.com/en/code-security/dependabot/working-with-dependabot/dependabot-options-reference#versioning-strategy) across the workspace and independent fixtures. Review manifest upgrades together with any feature and API changes, regenerate affected lockfiles, and rerun the minimum compiler and live contracts. For example, reqwest 0.13 drops the `rustls-tls` feature used by the 0.12 adapters, and rand 0.10 changes the OS randomness API used by the session store. Check security advisories separately even when no version update pull request is available.

Review private vulnerability reporting, required checks and default branch write permissions in repository settings. The local checks do not configure these settings.

## Documentation builds

The [documentation workflow](../.github/workflows/pages.yml) builds the public guides, checks links and exercises the site in Chrome. The [site guide](../site/README.md) covers local previews and the manual deployment option. Only the generated site directory is eligible for publication. Keep private reports out of the [page list](../site/pages.mjs).
