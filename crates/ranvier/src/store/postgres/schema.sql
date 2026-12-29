-- One row for every execution, as it is now. The columns up to `ended_at` may
-- be read by the application; they do not change in a patch release.
CREATE TABLE IF NOT EXISTS {execution} (
  id text PRIMARY KEY,
  workflow text NOT NULL,
  state text NOT NULL,
  step text,
  reason text,
  caller json NOT NULL,
  tenant text,
  parent text,
  late boolean NOT NULL DEFAULT false,
  started_at timestamptz NOT NULL,
  updated_at timestamptz NOT NULL,
  ended_at timestamptz,
  revision bigint NOT NULL,
  stands boolean NOT NULL,
  plan text NOT NULL,
  runner uuid,
  wake_at timestamptz,
  position json NOT NULL,
  trouble bigint NOT NULL DEFAULT 0,
  troubled_at timestamptz,
  told bigint NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS {execution_wake} ON {execution} (wake_at)
  WHERE runner IS NULL AND ended_at IS NULL;
CREATE INDEX IF NOT EXISTS {execution_runner} ON {execution} (runner)
  WHERE runner IS NOT NULL;
CREATE INDEX IF NOT EXISTS {execution_open} ON {execution} (id)
  WHERE ended_at IS NULL;
CREATE INDEX IF NOT EXISTS {execution_told} ON {execution} (id)
  WHERE trouble > told;
CREATE INDEX IF NOT EXISTS {execution_parent} ON {execution} (parent)
  WHERE parent IS NOT NULL;
CREATE TABLE IF NOT EXISTS {record} (
  execution text NOT NULL,
  seq bigint NOT NULL,
  append uuid NOT NULL,
  at timestamptz NOT NULL,
  kind text NOT NULL,
  body json NOT NULL,
  PRIMARY KEY (execution, seq)
);
CREATE TABLE IF NOT EXISTS {plan} (
  fingerprint text PRIMARY KEY,
  workflow text NOT NULL,
  version text,
  plan json NOT NULL,
  first_at timestamptz NOT NULL,
  offered_at timestamptz NOT NULL
);
CREATE TABLE IF NOT EXISTS {runner} (
  id uuid PRIMARY KEY,
  name text NOT NULL,
  seen_at timestamptz NOT NULL,
  plans text[] NOT NULL,
  schedules text[] NOT NULL
);
CREATE TABLE IF NOT EXISTS {schedule} (
  name text PRIMARY KEY,
  workflow text NOT NULL,
  rule json NOT NULL,
  fingerprint text NOT NULL,
  next_at timestamptz,
  held boolean NOT NULL DEFAULT false,
  held_by json,
  held_reason text,
  last text,
  skipped bigint NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS {format} (
  one boolean PRIMARY KEY DEFAULT true CHECK (one),
  version integer NOT NULL,
  mode text NOT NULL DEFAULT 'open' CHECK (mode IN ('open', 'draining', 'stopped')),
  mode_by json,
  mode_reason text,
  mode_at timestamptz,
  encryption_required boolean NOT NULL DEFAULT false
);
INSERT INTO {format} (version) VALUES (1) ON CONFLICT DO NOTHING;
