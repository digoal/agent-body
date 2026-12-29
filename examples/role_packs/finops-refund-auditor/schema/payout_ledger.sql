CREATE TABLE payout_ledger (
    id TEXT PRIMARY KEY,
    order_id TEXT NOT NULL,
    amount_cents BIGINT NOT NULL,
    currency TEXT NOT NULL DEFAULT 'CNY',
    status TEXT NOT NULL,
    cfo_approval_ticket TEXT,
    bank_account_hash TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE bank_settlement_log (
    id TEXT PRIMARY KEY,
    payout_id TEXT NOT NULL REFERENCES payout_ledger(id),
    settled_amount_cents BIGINT NOT NULL,
    settlement_date DATE NOT NULL,
    reconcile_status TEXT NOT NULL
);
