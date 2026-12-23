# Pass the Rustra workspace as a named BuildKit context.
FROM rust:1-bookworm AS builder
COPY --from=framework /Cargo.toml /framework/
COPY --from=framework /crates /framework/crates
COPY --from=framework /xtask /framework/xtask
COPY --from=framework /examples /framework/examples
WORKDIR /app
COPY . .
COPY Cargo.container.toml Cargo.toml
RUN cargo build --release && cp target/release/@NAME@ /server

FROM debian:bookworm-slim
WORKDIR /app
COPY --from=builder /server ./server
COPY application.toml .
USER 65532:65532
ENV RUSTRA__SERVER__HOST=0.0.0.0
EXPOSE 8080
ENTRYPOINT ["/app/server"]
