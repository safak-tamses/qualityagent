CREATE TABLE IF NOT EXISTS tenants (id TEXT PRIMARY KEY, name TEXT NOT NULL UNIQUE, created_at TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS teams (tenant_id TEXT NOT NULL, name TEXT NOT NULL, created_at TEXT NOT NULL, PRIMARY KEY (tenant_id, name));
CREATE TABLE IF NOT EXISTS tokens (
  hash TEXT PRIMARY KEY, tenant_id TEXT NOT NULL, team TEXT, role TEXT NOT NULL, created_at TEXT NOT NULL, revoked INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS sessions (
  tenant_id TEXT NOT NULL, team TEXT NOT NULL, id TEXT NOT NULL, repo TEXT NOT NULL, adapter TEXT NOT NULL, state TEXT NOT NULL,
  repair_rounds INTEGER NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL, PRIMARY KEY (tenant_id, id)
);
CREATE TABLE IF NOT EXISTS decisions (
  tenant_id TEXT NOT NULL, team TEXT NOT NULL, id TEXT NOT NULL, session_id TEXT NOT NULL, outcome TEXT NOT NULL,
  evaluated_at TEXT NOT NULL, json TEXT NOT NULL, PRIMARY KEY (tenant_id, id)
);
CREATE INDEX IF NOT EXISTS decisions_time ON decisions(tenant_id, evaluated_at);
CREATE TABLE IF NOT EXISTS policies (
  tenant_id TEXT NOT NULL, version INTEGER NOT NULL, text TEXT NOT NULL, sha256 TEXT NOT NULL, created_by TEXT NOT NULL,
  created_at TEXT NOT NULL, PRIMARY KEY (tenant_id, version)
);
CREATE TABLE IF NOT EXISTS rollouts (
  tenant_id TEXT PRIMARY KEY, stable INTEGER, canary INTEGER, percent INTEGER NOT NULL DEFAULT 0, teams TEXT NOT NULL DEFAULT '[]'
);
CREATE TABLE IF NOT EXISTS incidents (
  tenant_id TEXT NOT NULL, team TEXT NOT NULL, id TEXT NOT NULL, repo TEXT NOT NULL, path TEXT NOT NULL, title TEXT NOT NULL,
  session_id TEXT NOT NULL, agent TEXT NOT NULL, occurred_at TEXT NOT NULL, PRIMARY KEY (tenant_id, id)
);
CREATE TABLE IF NOT EXISTS sso (tenant_id TEXT PRIMARY KEY, issuer TEXT NOT NULL, json TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS agents (tenant_id TEXT NOT NULL, adapter TEXT NOT NULL, note TEXT, PRIMARY KEY (tenant_id, adapter));
CREATE TABLE IF NOT EXISTS audit (
  seq INTEGER PRIMARY KEY AUTOINCREMENT, tenant_id TEXT NOT NULL, actor TEXT NOT NULL, action TEXT NOT NULL, detail TEXT NOT NULL, at TEXT NOT NULL
);
