-- The jobs table holds every job and its idempotency key. The CHECKs restate
-- the invariants that `jobq::job::State` makes types of, so that a bug in a
-- store cannot write a job the rules forbid. (The Go reference has the same
-- schema; sqlx records applied migrations in `_sqlx_migrations`.)
CREATE TABLE jobs (
    id               uuid PRIMARY KEY,
    queue            text NOT NULL,
    state            text NOT NULL
                     CHECK (state IN ('queued', 'running', 'succeeded', 'dead', 'cancelled')),
    payload          jsonb NOT NULL CHECK (jsonb_typeof(payload) = 'object'),
    result           jsonb,
    last_error       text,
    attempt          integer NOT NULL CHECK (attempt >= 0),
    max_attempts     integer NOT NULL CHECK (max_attempts BETWEEN 1 AND 20),
    priority         integer NOT NULL CHECK (priority BETWEEN -100 AND 100),
    run_at           timestamptz NOT NULL,
    lease_expires_at timestamptz,
    worker           text,
    created_at       timestamptz NOT NULL,
    updated_at       timestamptz NOT NULL,
    idempotency_key  text,
    fingerprint      bytea,

    -- NULLs are distinct, so jobs without a key never collide.
    UNIQUE (queue, idempotency_key),
    CHECK ((idempotency_key IS NULL) = (fingerprint IS NULL)),
    CHECK ((state = 'running') = (worker IS NOT NULL)),
    CHECK ((state = 'running') = (lease_expires_at IS NOT NULL)),
    CHECK (result IS NULL OR state = 'succeeded')
);

-- A claim reads due queued jobs in claim order, and expired leases.
CREATE INDEX jobs_queued ON jobs (queue, priority DESC, run_at, created_at, id)
    WHERE state = 'queued';
CREATE INDEX jobs_running ON jobs (queue, lease_expires_at)
    WHERE state = 'running';
