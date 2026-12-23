# 0011. Require Rust 1.88 for the development preview

Accepted in G01. This decision updates the compiler baseline used through P14, including the compatibility assumptions in [the transport decision](0010-realtime.md).

## Context

The previous minimum was Rust 1.85. Keeping it would exclude updates to Diesel, time and the NATS dependency graph. A stable-only build can hide an incompatible change for users of the minimum toolchain.

## Decision

Use Rust 1.88 and edition 2024 for workspace packages, independent consumers and the CLI project template. Keep Cargo publication disabled for the repository packages. Commit the workspace and consumer lockfiles. Run the locked all-feature workspace tests on Rust 1.88.0 and run the complete verification matrix on stable.

Review driver updates with the live contracts for authentication, messaging and storage. Keep advisory findings visible in the [dependency review](../repository.md). The compiler change alone cannot move a database adapter beyond its upstream version constraints.

## Consequences

Users building this revision on an older compiler must upgrade. Projects generated previously keep their own manifests. A fresh application's lockfile can select different versions from the workspace. Test such applications independently. Revisit the minimum only with an explicit compatibility decision and a successful build on the proposed toolchain.
