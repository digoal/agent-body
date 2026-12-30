-- ext_workforce_hr_adapter 0.1.0 schema (strict ext_workforce_hr_adapter__* isolation)

CREATE TABLE IF NOT EXISTS ext_workforce_hr_adapter__rubric_runs (
    run_id              TEXT PRIMARY KEY,
    period              TEXT NOT NULL,
    rubric_id           TEXT NOT NULL,
    total_employees     INTEGER NOT NULL DEFAULT 0,
    veto_capped_count   INTEGER NOT NULL DEFAULT 0,
    goodhart_count      INTEGER NOT NULL DEFAULT 0,
    forced_ranking_off  INTEGER NOT NULL DEFAULT 1,
    evidence_sha256     TEXT NOT NULL,
    report_json         TEXT NOT NULL,
    created_at          TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS ext_workforce_hr_adapter__im_deliveries (
    delivery_id         TEXT PRIMARY KEY,
    run_id              TEXT NOT NULL,
    channel             TEXT NOT NULL,
    signed              INTEGER NOT NULL DEFAULT 0,
    status              TEXT NOT NULL,
    evidence_sha256     TEXT NOT NULL,
    created_at          TEXT NOT NULL
);
