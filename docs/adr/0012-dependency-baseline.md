# 0012. Require Rust 1.94.1 and migrate the database, login and broker adapters

This supersedes [the Rust 1.88 decision](0011-rust-baseline.md) for new builds. The earlier baseline cannot build the current SQLx, SeaORM and MongoDB drivers. See [the dependency review](../repository.md) for the corresponding advisories.

## Decision

Use Rust 1.94.1 in the workspace, all fixtures, generated manifests and minimum compiler CI. Keep stable Rust for formatting and Clippy. Use SQLx 0.9.1, Diesel 2.4, SeaORM 2 and MongoDB 3.11. Generate fixed SQL statements for transaction isolation and sort columns. Select Krafka 0.25 for explicit Kafka partitions with application-owned offsets. Retain the existing JSON Web Token verifier and apply distinct OIDC browser and bearer token policies.

## Upgrading an existing service

- Upgrade Rust before using this checkout. Rebuild the CLI. Keep deployment secrets outside the repository.
- Services that depend on SQLx directly should align with 0.9.1 and review the [SQLx changes](https://github.com/launchbadge/sqlx/blob/main/CHANGELOG.md). Pass static SQL and bind values separately. Refresh the service lockfile and any container manifest. Check database migrations against a disposable copy before deployment.
- The Kafka high-level connect call is unchanged. Native client users must update imports and supply a Krafka producer and an explicitly assigned consumer through the new PartitionClient. Disable auto-commit and retain existing checkpoint keys.
- Browser clients require confidential client credentials, PKCE S256, RS256 ID tokens and a single trusted client audience. Check the [security profile](../security.md) with the actual issuer.

## Verification

Run the [repository checks](../repository.md), including the eight locked consumers and the Docker integration suites for security, storage, messaging and generated projects. Keep advisory exceptions out of the dependency policy.
