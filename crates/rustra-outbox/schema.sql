-- Apply once per database. A queue maps to a single broker destination.
CREATE TABLE IF NOT EXISTS rustra_queues (
    queue text PRIMARY KEY, pending bigint NOT NULL CHECK (pending >= 0)
);
CREATE TABLE IF NOT EXISTS rustra_outbox (
    queue text NOT NULL REFERENCES rustra_queues, event_id text NOT NULL, body bytea NOT NULL,
    state text NOT NULL DEFAULT 'pending' CHECK (state IN ('pending','sent','dead')),
    attempts integer NOT NULL DEFAULT 0, due timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (queue, event_id)
);
CREATE INDEX IF NOT EXISTS rustra_due ON rustra_outbox(queue, due) WHERE state='pending';
CREATE TABLE IF NOT EXISTS rustra_inbox (
    queue text NOT NULL, subscriber text NOT NULL, event_id text NOT NULL, fingerprint bytea NOT NULL,
    state text NOT NULL DEFAULT 'pending' CHECK (state IN ('pending','applied','dead')),
    attempts integer NOT NULL DEFAULT 0, due timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (queue, subscriber, event_id)
);
CREATE TABLE IF NOT EXISTS rustra_dead_letters (
    queue text NOT NULL, subscriber text NOT NULL, event_id text NOT NULL, fingerprint bytea NOT NULL,
    body bytea NOT NULL, attempts integer NOT NULL, reason text NOT NULL,
    recorded_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (queue, subscriber, event_id, fingerprint)
);
CREATE TABLE IF NOT EXISTS rustra_offsets (
    queue text NOT NULL, subscriber text NOT NULL, partition_id integer NOT NULL,
    next_offset bigint NOT NULL CHECK (next_offset >= 0),
    PRIMARY KEY(queue, subscriber, partition_id)
);
