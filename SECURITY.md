# Security policy

Rustra is under development. The main branch is the only supported line. No release is approved for production use.

## Private reports

Do not post credentials, access tokens, private URLs, customer data or vulnerability details in an issue, pull request or public log. Use GitHub's **Report a vulnerability** option under **Security** if the repository has private reporting enabled. Otherwise contact a repository administrator through an established private channel. If no private channel is available, ask for a private contact without disclosing details.

Include the revision, operating system, Rust version, selected features, affected public entry point and expected behavior. Use a minimal synthetic example. Remove environment files, private paths, identity claims and secrets before sharing any output.

## Local checks

Use only disposable test services. Keep local overrides and credential files outside version control. Review the [dependency and repository checks](docs/repository.md) before sharing a snapshot. A passing test run alone does not clear a dependency advisory.
