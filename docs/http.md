# HTTP validation and errors

Enable `validation` for manual rules. Add `macros` for the `Validate` and `ApiError` derives.

## Try the users API

Run [the in-memory users service](../examples/users/src/lib.rs) with `cargo run -p users` on port 8080. Send `POST /users` with `application/json` and a body such as `{"email":"a@example.test","name":"Sam"}`. Read `GET /users/1` or `GET /users?page=1&size=20`. Data is private to one process and disappears at exit.

## Protect the router

Wrap the final Axum router in `rustra::error::protect(router, max_bytes)` to bound request bodies, add a process-local x-trace-id and normalize errors. This layer must surround application middleware. It replaces error bodies and preserves Allow, Retry-After and WWW-Authenticate. It logs the status and local identifier on internal failures. Public codes and validation field names must never contain user data. These identifiers do not implement distributed tracing. For Persian error summaries send Accept-Language with fa first.

## Validate input

`Validated<T>` runs JSON extraction and `Validate` before the handler. Implement violations manually or derive them using `non_empty` on strings, `min` on numbers, `nested` on another model, `custom = predicate` on a field and `check = function` on the struct. Use enum variants with `#[api(status=409,code="email_taken")]` to convert a domain error to `ApiError`. The derive currently accepts unit variants.

## HTTP status codes

| Status | Example |
| --- | --- |
| 201 / 204 | Created JSON or NoContent |
| 400 | malformed JSON or invalid path |
| 404 / 405 | absent resource or unsupported method |
| 409 | duplicate address |
| 413 / 415 | size or media rejection |
| 422 | invalid input or pagination |
| 500 | sanitized service failure |

## Pagination and uploads

Pagination is one-based and accepts 1–100 items. Axum handles Path, Query, HeaderMap, Form, Multipart and Json. Upload accepts application/octet-stream and exposes a Body. Consume it under the outer size limit and handle stream failures before committing writes. The extractor tests exercise each format with synthetic data. See [Axum multipart](https://docs.rs/axum/latest/axum/extract/struct.Multipart.html) and [Tower's request body limit](https://docs.rs/tower-http/latest/tower_http/limit/struct.RequestBodyLimitLayer.html).
