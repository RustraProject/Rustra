CREATE TABLE IF NOT EXISTS rustra_schedules (
    queue text NOT NULL,
    name text NOT NULL,
    specification text NOT NULL,
    next_ms bigint NOT NULL,
    previous_key text,
    PRIMARY KEY (queue,name),
    FOREIGN KEY (queue,previous_key) REFERENCES rustra_jobs(queue,job_key)
);
