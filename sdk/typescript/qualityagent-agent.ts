/**
 * QualityAgent Agent SDK (TypeScript / Node 18+, qualityagent-agent/v1).
 *
 * Kendi agent döngüsünü yazan ekipler için gate istemcisi; bağımlılığı yoktur. Yerel daemon'a
 * (`qualityagent serve`) `~/.qualityagent/runtime.json`'daki port ve token ile bağlanır.
 *
 *   import { Gate, runWithGate } from "./qualityagent-agent";
 *   const gate = await Gate.connect();
 *   const r = await runWithGate(async (task) => myAgent(task), "Add a /health endpoint", repoPath, { gate });
 *
 * Sözleşme: docs/agent-sdk.md. Şemalar: schemas/events/.
 */
import { randomUUID } from "node:crypto";
import { readFile } from "node:fs/promises";
import { homedir } from "node:os";
import { join, resolve } from "node:path";

export const PROTOCOL = "qualityagent-agent/v1";
export const ADAPTER = "agent-sdk";
const SCHEMA_VERSION = "1.0";

export class GateError extends Error {}

export interface Directive {
  action: "allow" | "continue" | "deny";
  message?: string;
  reason?: string;
  outcome?: string;
  raw: unknown;
}

const now = () => new Date().toISOString().replace(/\.(\d{3})Z$/, ".$1000000Z");

export class Gate {
  readonly base: string;
  readonly sessionId: string;
  private readonly token: string;
  private readonly agentVersion?: string;
  constructor(port: number, token: string, sessionId = `sdk-${randomUUID()}`, agentVersion?: string) {
    this.base = `http://127.0.0.1:${port}/v1`;
    this.token = token;
    this.sessionId = sessionId;
    this.agentVersion = agentVersion;
  }

  static async connect(opts: { home?: string; sessionId?: string; agentVersion?: string } = {}): Promise<Gate> {
    const home = opts.home ?? process.env.QUALITYAGENT_HOME ?? join(homedir(), ".qualityagent");
    let info: { port: number; token: string };
    try {
      info = JSON.parse(await readFile(join(home, "runtime.json"), "utf8"));
    } catch {
      throw new GateError(`QualityAgent daemon is not running (${join(home, "runtime.json")} not found); start it with \`qualityagent serve\``);
    }
    return new Gate(info.port, info.token, opts.sessionId, opts.agentVersion);
  }

  private async request(path: string, body: unknown): Promise<any> {
    let r: Response;
    try {
      r = await fetch(this.base + path, { method: "POST", headers: { Authorization: `Bearer ${this.token}`, "Content-Type": "application/json" }, body: JSON.stringify(body) });
    } catch (e) {
      throw new GateError(`POST ${path}: ${(e as Error).message}`);
    }
    const text = await r.text();
    if (!r.ok) {
      let msg = text;
      try { msg = JSON.parse(text).error ?? text; } catch { /* düz metin */ }
      throw new GateError(`POST ${path}: HTTP ${r.status}: ${msg}`);
    }
    return text ? JSON.parse(text) : {};
  }

  async event(eventType: string, cwd: string, payload: Record<string, unknown> = {}, stopHookActive = false): Promise<Directive> {
    const r = await this.request("/adapter-events", {
      adapter: ADAPTER,
      externalSessionId: this.sessionId,
      cwd: resolve(cwd),
      stopHookActive,
      event: {
        eventId: `evt_${randomUUID().replace(/-/g, "")}`,
        eventType,
        schemaVersion: SCHEMA_VERSION,
        occurredAt: now(),
        correlationId: `cor_${randomUUID().replace(/-/g, "")}`,
        source: { type: "coding-agent-adapter", id: ADAPTER, ...(this.agentVersion ? { version: this.agentVersion } : {}) },
        payload,
      },
    });
    const d = r.directive ?? { action: "allow" };
    return { action: d.action, message: d.message, reason: d.reason, outcome: r.decision?.outcome, raw: r };
  }

  promptSubmitted(cwd: string, prompt: string) { return this.event("coding-agent.prompt-submitted", cwd, { prompt }); }
  beforeTool(cwd: string, tool: string, args: Record<string, unknown> = {}) { return this.event("coding-agent.tool-pre", cwd, { tool, arguments: args }); }
  afterTool(cwd: string, tool: string, paths: string[] = []) { return this.event("coding-agent.tool-post", cwd, { tool, paths }); }
  /** Tur sonu: gate çalışır. `continue` dönerse `reason` agent'a verilecek düzeltme görevidir. */
  turnCompleted(cwd: string, stopHookActive = false) { return this.event("coding-agent.turn-completed", cwd, {}, stopHookActive); }
}

export async function runWithGate(agent: (task: string) => Promise<unknown>, prompt: string, cwd: string, opts: { gate?: Gate; maxRounds?: number } = {}) {
  const gate = opts.gate ?? (await Gate.connect());
  const max = opts.maxRounds ?? 5;
  await gate.promptSubmitted(cwd, prompt);
  let task = prompt;
  let d: Directive = { action: "allow", raw: {} };
  for (let rounds = 1; rounds <= max; rounds++) {
    await agent(task);
    d = await gate.turnCompleted(cwd, rounds > 1);
    if (d.action !== "continue") return { outcome: d.outcome, rounds, directive: d };
    task = d.reason ?? "";
  }
  return { outcome: d.outcome, rounds: max, directive: d };
}
