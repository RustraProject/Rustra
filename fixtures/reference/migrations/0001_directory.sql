CREATE TABLE directory_users (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 100),
    email text NOT NULL UNIQUE CHECK (char_length(email) BETWEEN 3 AND 254)
);
