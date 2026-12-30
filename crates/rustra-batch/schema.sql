CREATE TABLE IF NOT EXISTS rustra_batches (
    batch_name text PRIMARY KEY,
    total bigint NOT NULL CHECK (total>=0),
    cursor_pos bigint NOT NULL DEFAULT 0 CHECK (cursor_pos BETWEEN 0 AND total)
);
