# API contracts and generated clients

The optional openapi feature provides Api and Contract for OpenAPI 3.0.x JSON. Register a method, path, handler and operation metadata together. [The users contract](../examples/users/src/contract.rs) demonstrates body and response schemas, examples, validation constraints, query filters, public operations and error statuses. An operation's security field documents its policy. It does not enforce authorization.

The users executable serves no documentation unless explicitly enabled. To serve the reference UI locally, install the pinned browser assets with `npm ci --prefix tools/clients --ignore-scripts --no-audit` and run `cargo run -p users -- --docs`. Visit http://127.0.0.1:8080/docs or save /openapi.json. The UI serves its script and stylesheet locally with the external validator disabled.

## Offline compatibility checks

The [users snapshot](../examples/users/generated/openapi.json) and its sibling files are checked against two fresh exports in the client job. When intentionally changing this contract, export to a fresh directory, review the compatibility report and replace only the reviewed files.

```sh
cargo run --locked -p rustra-cli -- api check --baseline old.json --current new.json
cargo run --locked -p rustra-cli -- api export --input new.json --out generated
```

The check command reports JSON Pointer locations. Exit 0 means no detected incompatibility, including new optional properties. Exit 1 indicates a breaking change such as path removal, adding required request fields or a type change. Exit 2 indicates invalid input, file errors or changes requiring review. A document with both a known break and an uncertain change returns 1 and reports both. Only local references are supported. This policy is conservative and does not implement full schema subsumption.

Generation produces openapi.json, a Postman collection and source files for three HTTP clients. Use snake_case operation identifiers, an optional integer path parameter named id, an optional pre-encoded query string and JSON request bodies. The methods expose the HTTP response, including non-success statuses. The Rust client uses blocking Reqwest, TypeScript uses fetch and Java uses java.net.http. These clients do not generate model classes or authentication flows. Unsupported parameter shapes return an error. Repeated export into an identical directory is allowed. Existing different files are preserved.

Run `python tools/clients.py` with stable Rust, Python 3, Node 22+ and JDK 21 after npm ci. It starts an ephemeral loopback process, checks local documentation, compares two independent exports, compiles all three clients and exercises successful and failed calls. The CLI exit codes are independently tested by `cargo test -p rustra-cli`.

References include the [OpenAPI 3.0 specification](https://spec.openapis.org/oas/v3.0.3.html) and the [openapiv3 data model](https://docs.rs/openapiv3/latest/openapiv3/struct.OpenAPI.html).
