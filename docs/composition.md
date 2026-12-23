# Dependency injection and controllers

## Explicit static wiring

Enable the `di` feature and import `rustra::di::wire`. The two blocks expand to local bindings and a closure. Values in the shared block are built once. The request block runs on each invocation. Use simple constructor calls for transient values.

```rust
use rustra::di::wire;
let compute = wire! {
    shared { base: u32 = 2; }
    request { doubled: u32 = base * 2; }
    => doubled
};
assert_eq!(compute(), 4);
```

Declare providers before use. Rust checks missing bindings and forward references including cycles. Repeated names are invalid. A shared initializer cannot reference a later request binding. The compiler points to the invalid expression or duplicate binding. The macro uses ordinary Rust expressions, including any variables captured from outside the invocation. No runtime container or allocation is generated for static resolution.

## Runtime graph

```rust
use rustra::di::{key, Module, Scope};
let base = key::<u32>().named("base");
let services = Module::new("example")
    .provide(base, Scope::Singleton, (), |_| 2)
    .provide(key::<String>(), Scope::Request, base, |n| n.to_string())
    .build()?;
let request = services.request();
assert_eq!(request.get(key::<String>())?.as_str(), "2");
# Ok::<(), rustra::di::Error>(())
```

A key identifies a concrete type and optional qualifier. Use `key::<T>().optional()` for an absent dependency, tuples for multiple inputs and `include` to compose modules. A named key must match explicitly. Use `replace` on a fresh module for isolated tests. Call build before binding the service. Missing and ambiguous keys, cycles and direct or indirect singleton capture of request state fail validation with a path and suggestion. `bindings()` lists the module, qualified type and lifetime.

Constructors are synchronous and infallible. Use plugins for fallible resource startup. Each request owns its own slots, singleton slots belong to the container, and transient services are constructed on demand. Share a container across workers and create a fresh request handle per request.

## Controllers

Enable `macros` for the controller, routes, service, Inject, Configuration and main macros. The [controllers example](../examples/controllers/src/lib.rs) uses a dependency renamed to kit. Run `cargo run -p controllers -- --server.port=9090` and request `GET /users/42`. The executable returns `User 42`. POST /users/ includes the trailing slash.

- Inject and service generate a typed `inject` constructor for named fields. Generic field types remain concrete at instantiation. Constructors do not scan the workspace.
- Configuration reads a deserializable struct from the named top-level settings table. Use `#[config(prefix = "messages")]` on a type deriving both Configuration and serde::Deserialize.
- A controller has a static prefix and an inherent routes impl. Annotate async methods taking &self with get, post, put, patch, delete, head or options. Use one `Path(id): Path<u64>` for `/{id}`. The generated `show_uri(42)` encodes one segment. Use explicit Axum extractors for complex templates.
- Route generation expands to the same `Routes::at` calls used by explicit handlers. Inspect expansions with cargo-expand if installed. Compose checked groups with `Routes::group` before binding. Attach Tower layers at endpoint, group and application scope, from inner to outer. The parity tests show custom header predicates and partial Axum integration.
- The raw `App::route` and `App::merge` escape hatches follow Axum's own registration behavior. Use checked groups to report conflicts as RouteError.

Run `cargo test -p controllers -p rustra-di` for valid applications and compile-failure cases.
