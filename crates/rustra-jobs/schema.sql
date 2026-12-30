CREATE TABLE IF NOT EXISTS rustra_jobs (
    queue text NOT NULL,
    job_key text NOT NULL,
    body bytea NOT NULL,
    state text NOT NULL CHECK (state IN ('pending','running','succeeded','failed')),
    due_ms bigint NOT NULL,
    attempts integer NOT NULL DEFAULT 0,
    max_attempts integer NOT NULL CHECK (max_attempts BETWEEN 1 AND 32),
    CHECK (attempts BETWEEN 0 AND max_attempts),
    PRIMARY KEY (queue,job_key)
);
CREATE INDEX IF NOT EXISTS rustra_jobs_due ON rustra_jobs(queue,due_ms,job_key)
    WHERE state IN ('pending','running');
