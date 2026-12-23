# 0004. Share route registration and keep documentation opt-in

P08 uses the openapiv3 data model to validate OpenAPI 3.0 JSON. The registry combines Axum route registration, a method, a path and an operation object. This lets manual and generated handlers supply metadata without a second path list. Payload schemas and validation constraints still require explicit metadata. A parity suite checks the users profile, which has integer identifiers, JSON input and optional pagination.

Exporting a deterministic operation subset makes all three clients testable without a hosted generator. Rust uses blocking Reqwest with the fixture configured for plain HTTP on loopback. Java uses HttpClient. TypeScript uses fetch. Application integration and transport policies for protected services remain separate work. The clients return transport responses and leave model deserialization to callers.

The comparison command reports a manual-review result for unclassified differences. The implementation uses local references and finite tree comparisons. It is not a general proof of semantic equivalence. Swagger UI assets are served locally only when requested, with remote validation disabled.
