-- The ledger's read model: one row per order the ledger has seen, written by
-- its event subscribers. `cents` is what the whole order came to.
CREATE TABLE sales (
  order_id TEXT PRIMARY KEY,
  sku TEXT NOT NULL,
  qty INTEGER NOT NULL,
  cents INTEGER NOT NULL,
  customer TEXT NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('placed', 'cancelled'))
);

CREATE INDEX sales_by_sku ON sales (sku, status);
