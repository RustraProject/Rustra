CREATE TABLE stock (
    sku text PRIMARY KEY,
    available integer NOT NULL CHECK (available >= 0)
);
INSERT INTO stock VALUES ('book', 5), ('pen', 1);

CREATE TABLE purchases (
    request_id text PRIMARY KEY,
    sku text NOT NULL,
    quantity integer NOT NULL CHECK (quantity BETWEEN 1 AND 100),
    workflow text NOT NULL CHECK (workflow IN ('local', 'saga')),
    state text NOT NULL CHECK (state IN ('pending','reserved','compensating','confirmed','cancelled','sold_out')),
    revision integer NOT NULL DEFAULT 1 CHECK (revision > 0),
    due timestamptz NOT NULL DEFAULT clock_timestamp(),
    trace_id text NOT NULL
);
CREATE INDEX saga_due ON purchases(due,request_id)
    WHERE state IN ('pending','reserved','compensating');

-- GET endpoints use this versioned projection, never the command table.
CREATE TABLE order_view (
    request_id text PRIMARY KEY, sku text NOT NULL,
    quantity integer NOT NULL, state text NOT NULL, revision integer NOT NULL,
    trace_id text NOT NULL
);
