-- What people and programs did. Whoever writes needs INSERT and nothing else.
CREATE TABLE IF NOT EXISTS {audit} (
  id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  at timestamptz NOT NULL DEFAULT clock_timestamp(),
  what text NOT NULL,
  target text,
  subject text NOT NULL,
  via text,
  agent boolean NOT NULL,
  tenant text,
  reason text,
  outcome text,
  request text,
  detail text,
  seal bigint,
  place integer
);
CREATE INDEX IF NOT EXISTS {audit_open} ON {audit} (id) WHERE seal IS NULL;
CREATE UNIQUE INDEX IF NOT EXISTS {audit_place} ON {audit} (seal, place);
CREATE INDEX IF NOT EXISTS {audit_target} ON {audit} (target, id);
CREATE INDEX IF NOT EXISTS {audit_subject} ON {audit} (subject, id);
-- One row for every seal. It stays when its entries are in a file.
CREATE TABLE IF NOT EXISTS {seal} (
  number bigint PRIMARY KEY,
  at bigint NOT NULL,
  first_at bigint NOT NULL,
  last_at bigint NOT NULL,
  count integer NOT NULL,
  digest text NOT NULL,
  previous text NOT NULL,
  key text NOT NULL,
  mac text NOT NULL,
  anchored_at timestamptz,
  archived_at timestamptz,
  archived_mac text
);
