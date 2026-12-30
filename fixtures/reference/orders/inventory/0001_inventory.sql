CREATE TABLE remote_stock (
    sku text PRIMARY KEY,
    available integer NOT NULL CHECK (available >= 0),
    sale_allowed boolean NOT NULL
);
INSERT INTO remote_stock VALUES ('book',5,true),('withdrawn',2,false);
CREATE TABLE reservations (
    request_id text PRIMARY KEY,
    sku text NOT NULL, quantity integer NOT NULL CHECK (quantity BETWEEN 1 AND 100),
    state text NOT NULL CHECK (state IN ('held','committed','released','unavailable'))
);
