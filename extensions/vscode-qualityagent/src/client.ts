// Core daemon istemcisi: ~/.qualityagent/runtime.json (port + token, 0600) üzerinden
// yalnızca 127.0.0.1'e bağlanır. Sözleşmeler `schemas/` altındaki JSON Schema'larla aynıdır.
import * as fs from "fs";
import * as http from "http";
import * as os from "os";
import * as path from "path";
import type { MetricsLike } from "./logic";

export interface RuntimeInfo { port: number; token: string; pid: number; version: string; gatewayUrl?: string }

export interface Finding {
  source: { provider: string; ruleId: string };
  severity: string;
  message: string;
  location: { path: string; startLine?: number; endLine?: number };
}
export interface ProviderStatus {
  id: string; displayName: string;
  health: { status: "healthy" | "degraded" | "unhealthy"; reason?: string };
}
export interface GateDecision { id: string; outcome: string; reasons: unknown[]; blockingFindings: Finding[] }
export interface QualitySession {
  id: string; repoRoot: string; candidateRoot: string; state: string; isolation: string; enforcement: string;
  agent: { adapter: string; externalSessionId?: string }; repairCount: number; maxRepairLoops: number; updatedAt: string;
}
export interface SessionView {
  session: QualitySession;
  mode: { requested: string; effective: string; missingForStrict: string[] };
  latestDecision?: GateDecision; candidatePatch?: string;
}
export type Directive = { action: "allow"; message?: string } | { action: "continue"; reason: string } | { action: "deny"; reason: string };
export interface EventResponse { sessionId?: string; directive: Directive; decision?: GateDecision; state?: string }

export function homeDir(setting: string): string {
  if (setting) { return setting; }
  return process.env.QUALITYAGENT_HOME || path.join(os.homedir(), ".qualityagent");
}

export function readRuntime(home: string): RuntimeInfo | undefined {
  try { return JSON.parse(fs.readFileSync(path.join(home, "runtime.json"), "utf8")); } catch { return undefined; }
}

export class CoreClient {
  constructor(private readonly home: string) {}

  private request<T>(method: string, p: string, body?: unknown, timeoutMs = 600_000): Promise<T> {
    const rt = readRuntime(this.home);
    if (!rt) { return Promise.reject(new Error("QualityAgent daemon is not running")); }
    const data = body === undefined ? undefined : Buffer.from(JSON.stringify(body));
    return new Promise((resolve, reject) => {
      const req = http.request({
        host: "127.0.0.1", port: rt.port, path: `/v1${p}`, method, timeout: timeoutMs,
        headers: { authorization: `Bearer ${rt.token}`, "content-type": "application/json", ...(data ? { "content-length": data.length } : {}) },
      }, (res) => {
        const chunks: Buffer[] = [];
        res.on("data", (c) => chunks.push(c));
        res.on("end", () => {
          const text = Buffer.concat(chunks).toString("utf8");
          if ((res.statusCode ?? 500) >= 300) {
            let msg = text;
            try { msg = JSON.parse(text).error ?? text; } catch { /* düz metin */ }
            reject(new Error(`HTTP ${res.statusCode}: ${msg}`));
            return;
          }
          try { resolve(JSON.parse(text)); } catch (e) { reject(e); }
        });
      });
      req.on("error", reject);
      req.on("timeout", () => req.destroy(new Error("timeout")));
      if (data) { req.write(data); }
      req.end();
    });
  }

  ideOpenRequests(): Promise<{ paths: string[] }> { return this.request("GET", "/ide/open-requests", undefined, 2000); }
  ideSync(client: string, roots: string[]): Promise<{ requests: { path: string; sha256: string }[] }> {
    return this.request("POST", "/ide/sync", { client, roots }, 2000);
  }
  ideSyncAcks(acks: { path: string; sha256: string; inSync: boolean }[]): Promise<unknown> {
    return this.request("POST", "/ide/sync-acks", { acks }, 2000);
  }
  health(): Promise<{ status: string }> { return this.request("GET", "/health", undefined, 2000); }
  capabilities(): Promise<{ version: string; providers: ProviderStatus[] }> { return this.request("GET", "/capabilities", undefined, 15000); }
  metrics(days = 30): Promise<MetricsLike> { return this.request("GET", `/metrics?days=${days}`, undefined, 5000); }
  shutdown(): Promise<unknown> { return this.request("POST", "/shutdown", {}, 3000); }
  sessions(limit = 50): Promise<QualitySession[]> { return this.request("GET", `/sessions?limit=${limit}`); }
  session(id: string): Promise<SessionView> { return this.request("GET", `/sessions/${id}`); }
  create(p: string, adapter: string, isolation: string): Promise<SessionView> {
    return this.request("POST", "/sessions", { path: p, adapter, isolation });
  }
  validate(id: string): Promise<EventResponse> { return this.request("POST", `/sessions/${id}/validate`, {}); }
  promote(id: string, override = false, justification?: string): Promise<{ state: string; files: string[]; overridden: boolean }> {
    return this.request("POST", `/sessions/${id}/promote`, { overrideUnverified: override, justification });
  }
  runManaged(p: string, prompt: string): Promise<SessionView> { return this.request("POST", "/runtime/runs", { path: p, prompt }); }
  run(id: string): Promise<{ running: boolean; error?: string; report?: { finalMessage: string; state: string; llmCalls: number; gateRounds: number } }> {
    return this.request("GET", `/runtime/runs/${id}`);
  }
  cancel(id: string): Promise<SessionView> { return this.request("POST", `/sessions/${id}/cancel`, {}); }
  event(id: string, eventType: string, payload: unknown): Promise<EventResponse> {
    const now = new Date().toISOString();
    const eventId = `evt_${Date.now().toString(16)}_${Math.random().toString(16).slice(2)}`;
    return this.request("POST", `/sessions/${id}/events`, {
      eventId, eventType, schemaVersion: "1.0", occurredAt: now, correlationId: eventId,
      source: { type: "ide-client", id: "vscode-qualityagent", version: "0.1.0" }, payload,
    });
  }
}
