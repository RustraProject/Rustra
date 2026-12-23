# 0001. Own the HTTP connection lifecycle

Accepted for P01–P02. Axum routers remain normal Tower services. The baseline uses axum::serve. The framework drives the same router through Hyper HTTP/1 and tracks each connection in a Tokio JoinSet. Dropping an outer timeout alone cannot prove that every connection stopped. Owning the tasks lets tests verify cancellation and joining before plugin teardown. The tradeoff is responsibility for connection limits, timers and shutdown behavior. HTTP/2 and upgrades need separate validation.

Core contains plugin contracts and phase values. Context exposes a read handle. Configuration builds immutable validated inputs. The web adapter joins these parts. A consumer that only uses core does not link a network runtime.

API references include [Axum Router](https://docs.rs/axum/latest/axum/struct.Router.html), [Hyper HTTP/1](https://docs.rs/hyper/latest/hyper/server/conn/http1/struct.Connection.html) and [Tokio JoinSet](https://docs.rs/tokio/latest/tokio/task/struct.JoinSet.html).
