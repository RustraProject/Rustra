CREATE TABLE stock (
    id BIGINT PRIMARY KEY,
    available INTEGER NOT NULL CHECK (available >= 0)
);
CREATE TABLE orders (
    id BIGINT PRIMARY KEY,
    stock_id BIGINT NOT NULL REFERENCES stock(id) DEFERRABLE INITIALLY DEFERRED
);
CREATE TABLE outbox (
    order_id BIGINT PRIMARY KEY REFERENCES orders(id),
    event_type TEXT NOT NULL
);
