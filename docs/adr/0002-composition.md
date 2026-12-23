# 0002. Separate static constructors from runtime graph validation

Static construction is ordinary Rust, emitted by the optional wire and constructor macros. Dynamic graphs are built from sealed typed input lists. A factory receives declared dependencies instead of a service locator. This makes its edges visible before any constructor runs. An iterative global mutex would serialize unrelated services. Instead each cached binding uses OnceLock, with separate storage per request. A graph audit accounts for transient paths under singletons. Cycles must fail before lazy initialization to prevent reentrant waits.

Proc macros generate public builder calls and locate the caller's dependency name via proc-macro-crate. This works with local aliases. The proc-macro implementation never imports the runtime. [Syn](https://docs.rs/syn/2.0.119/syn/struct.ItemImpl.html) parses method signatures. [Quote](https://docs.rs/quote/latest/quote/) emits the explicit implementation.
