-- Billing core schema (PostgreSQL)

CREATE TABLE IF NOT EXISTS orders (
    id              TEXT PRIMARY KEY,
    tenant_id       TEXT NOT NULL,
    amount_cents    BIGINT NOT NULL,
    status          TEXT NOT NULL,
    customer_email  TEXT,
    customer_phone  TEXT,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS refund_ledger (
    id              TEXT PRIMARY KEY,
    order_id        TEXT NOT NULL REFERENCES orders(id),
    amount_cents    BIGINT NOT NULL,
    status          TEXT NOT NULL,
    approver_primary   TEXT,
    approver_secondary TEXT,
    reason          TEXT,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);
