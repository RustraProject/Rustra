CREATE TABLE products (id INTEGER PRIMARY KEY, label TEXT NOT NULL UNIQUE);
CREATE INDEX products_label_lookup ON products(label);
