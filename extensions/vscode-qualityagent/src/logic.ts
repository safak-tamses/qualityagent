// Saf (vscode'a bağımlı olmayan) yardımcılar; birim testleri `src/test/` altındadır.
import * as crypto from "crypto";
import * as fs from "fs";
import * as path from "path";

/** Oturum başlatma menüsündeki agent seçenekleri. `isolation` Core'un strateji adıdır. */
export const AGENT_CHOICES = [
  { label: "claude-code", description: "Claude Code in an isolated candidate worktree (Strict)", isolation: "worktree" },
  { label: "copilot-vscode", description: "GitHub Copilot Chat agent mode in this workspace, snapshot + revert (Assisted)", isolation: "snapshot-revert" },
  { label: "copilot-cli", description: "GitHub Copilot CLI in this workspace, snapshot + revert (Assisted)", isolation: "snapshot-revert" },
  { label: "llm-gateway", description: "OpenAI-compatible client through the LLM gateway (Assisted)", isolation: "snapshot-revert" },
  { label: "ide-manual", description: "Validate my own changes on demand", isolation: "snapshot-revert" },
] as const;

export interface HookTarget {
  /** `qa-hook install <arg>` argümanı. */
  arg: "claude-code" | "copilot" | "copilot-cli";
  /** Hook dosyasının repo köküne göre yolu (Core bu dosyaları candidate'a taşır / exclude'a alır). */
  file: string;
  /** Kullanıcıya gösterilecek ek not. */
  note?: string;
}

export const HOOK_TARGETS: Record<HookTarget["arg"], HookTarget> = {
  "claude-code": { arg: "claude-code", file: ".claude/settings.json" },
  copilot: { arg: "copilot", file: ".github/hooks/qualityagent.json", note: "Requires VS Code agent hooks (Preview) enabled for Copilot Chat." },
  "copilot-cli": {
    arg: "copilot-cli",
    file: ".github/hooks/qualityagent-copilot-cli.json",
    note: "Copilot CLI runs repository hooks only in trusted folders. Trust this folder in Copilot CLI.",
  },
};

/** Oturum seçimindeki adapter'dan hook hedefi. Hook gerektirmeyen adapter'lar için `undefined`. */
export function hookTargetFor(adapter: string): HookTarget | undefined {
  if (adapter === "claude-code") { return HOOK_TARGETS["claude-code"]; }
  if (adapter === "copilot-vscode") { return HOOK_TARGETS.copilot; }
  if (adapter === "copilot-cli") { return HOOK_TARGETS["copilot-cli"]; }
  return undefined;
}

/**
 * Editör buffer'ı diskteki (hash'i verilen) içerikle aynı mı? `undefined`: bu pencereye ait değil
 * ya da disk hash'i tutmuyor. `doc` açık belge yoksa `undefined` verilir (disk okunur).
 */
export function bufferInSync(raw: Buffer, sha256: string, doc?: { isDirty: boolean; text: string }): boolean | undefined {
  if (crypto.createHash("sha256").update(raw).digest("hex") !== sha256) { return undefined; }
  // Açık değilse SonarQube for IDE diski okur.
  if (!doc) { return true; }
  return !doc.isDirty && raw.toString("utf8").replace(/^﻿/, "") === doc.text;
}

// ---------------------------------------------------------------------------
// Basit arayüz: üç seçenek + Quality Gate anahtarı.
// ---------------------------------------------------------------------------
export type AgentChoice = "copilot" | "claude" | "local-llm";

export const AGENTS: { id: AgentChoice; label: string; detail: string }[] = [
  { id: "copilot", label: "GitHub Copilot", detail: "Copilot Chat (agent mode) and Copilot CLI" },
  { id: "claude", label: "Claude Code", detail: "Claude Code chat panel and claude CLI" },
  { id: "local-llm", label: "Local LLM", detail: "Any OpenAI-compatible client (Continue, Cline…)" },
];

/** Core'un okuduğu anahtar dosyası (bkz. `qa-ipc::gate_switch`). */
export const SWITCH_FILE = ".qualityagent/gate.json";

export interface GateSwitch { enabled: boolean; agent?: AgentChoice }

export function isAgent(v: unknown): v is AgentChoice {
  return v === "copilot" || v === "claude" || v === "local-llm";
}

export function readSwitch(root: string): GateSwitch | undefined {
  try {
    const v = JSON.parse(fs.readFileSync(path.join(root, SWITCH_FILE), "utf8"));
    if (typeof v?.enabled !== "boolean") { return undefined; }
    return { enabled: v.enabled, agent: isAgent(v.agent) ? v.agent : undefined };
  } catch { return undefined; }
}

export function writeSwitch(root: string, sw: GateSwitch): void {
  const p = path.join(root, SWITCH_FILE);
  fs.mkdirSync(path.dirname(p), { recursive: true });
  fs.writeFileSync(p, JSON.stringify(sw, null, 2) + "\n");
}

/** Seçeneğin kurması gereken `qa-hook install` hedefleri (chat + CLI). */
export function hookInstallsFor(agent: AgentChoice): HookTarget["arg"][] {
  switch (agent) {
    case "copilot": return ["copilot", "copilot-cli"];
    case "claude": return ["claude-code"];
    case "local-llm": return [];
  }
}

/** Seçeneğin Core'daki adapter kimlikleri (oturum listesini süzmek için). */
export function adaptersFor(agent: AgentChoice): string[] {
  switch (agent) {
    case "copilot": return ["copilot-vscode", "copilot-cli"];
    case "claude": return ["claude-code"];
    case "local-llm": return ["llm-gateway"];
  }
}

/** Gateway upstream'i için OpenAI-compatible taban URL'si (http/https, `/v1` önerilir). */
export function validLlmUrl(u: string): boolean {
  try {
    const x = new URL(u.trim());
    return x.protocol === "http:" || x.protocol === "https:";
  } catch { return false; }
}

export const LLM_KEY_SECRET = "QUALITYAGENT_LLM_API_KEY";

/** Daemon'ın `serve` argümanları. Gateway yalnızca Local LLM açıkken başlatılır. */
export function serveArgs(o: { agent?: AgentChoice; enabled: boolean; llmUrl?: string; root?: string; llmKeySet?: boolean }): string[] {
  const args = ["serve"];
  if (o.enabled && o.agent === "local-llm" && o.llmUrl && validLlmUrl(o.llmUrl)) {
    args.push("--gateway-upstream", o.llmUrl.trim().replace(/\/+$/, ""));
    if (o.root) { args.push("--gateway-workspace", o.root); }
    if (o.llmKeySet) { args.push("--gateway-key-env", LLM_KEY_SECRET); }
  }
  return args;
}

/** Bu argümanlar gateway istiyor mu? */
export function wantsGateway(args: string[]): boolean {
  return args.includes("--gateway-upstream");
}

/** Panelde gösterilen doğrulayıcı adları. Bilinmeyen provider'lar kimlikleriyle gösterilir. */
export const VALIDATOR_LABELS: Record<string, string> = {
  "sonarqube-ide": "SonarQube for IDE",
  secrets: "Secret detection",
  sast: "SAST (OpenGrep / Semgrep)",
  sca: "Dependencies (OSV-Scanner)",
  pattern: "Pattern rules",
};

export function validatorLabel(id: string): string {
  return VALIDATOR_LABELS[id] ?? id;
}

export interface MetricsLike {
  verifiedTurns: number;
  catchRate: number;
  sessionsWithFail: number;
  autoFixedSessions: number;
  autoFixRate: number;
  avgRepairRounds: number;
  topRules: { rule: string; count: number }[];
}

/** Panelin "son 30 gün" satırı; henüz doğrulanmış tur yoksa `undefined`. */
export function metricsSummary(m: MetricsLike | undefined): string | undefined {
  if (!m || m.verifiedTurns === 0) { return undefined; }
  const pct = (x: number) => `${Math.round(x * 100)}%`;
  let s = `${m.verifiedTurns} checks · blocked ${pct(m.catchRate)}`;
  if (m.sessionsWithFail > 0) {
    s += ` · fixed by the assistant ${pct(m.autoFixRate)} (${m.autoFixedSessions}/${m.sessionsWithFail}, avg ${m.avgRepairRounds.toFixed(1)} rounds)`;
  }
  if (m.topRules.length > 0) { s += ` · top rule ${m.topRules[0].rule} (${m.topRules[0].count})`; }
  return s;
}

export interface FindingLike {
  source: { provider: string; ruleId: string };
  severity: string;
  message: string;
  location: { path: string; startLine?: number };
}

export interface FindingGroup {
  provider: string;
  label: string;
  total: number;
  findings: { rule: string; severity: string; message: string; where: string }[];
}

const SEVERITY_RANK: Record<string, number> = { blocker: 5, critical: 4, major: 3, minor: 2, info: 1 };

/**
 * Engelleyen bulguları provider'a göre gruplar. Gruplar en ciddi bulgusu en yüksek
 * olan önce gelecek şekilde, grup içindeki bulgular da önem derecesine göre sıralanır.
 * Her grupta en fazla `perGroup` bulgu tutulur; `total` gerçek sayıyı verir.
 */
export function groupFindings(findings: FindingLike[], perGroup = 5): FindingGroup[] {
  const rank = (s: string) => SEVERITY_RANK[s.toLowerCase()] ?? 0;
  const by = new Map<string, FindingLike[]>();
  for (const f of findings) {
    const list = by.get(f.source.provider) ?? [];
    list.push(f);
    by.set(f.source.provider, list);
  }
  const groups = [...by.entries()].map(([provider, list]) => {
    const sorted = [...list].sort((a, b) => rank(b.severity) - rank(a.severity));
    return {
      provider,
      label: validatorLabel(provider),
      total: list.length,
      top: rank(sorted[0].severity),
      findings: sorted.slice(0, perGroup).map((f) => ({
        rule: f.source.ruleId,
        severity: f.severity.toUpperCase(),
        message: f.message,
        where: `${f.location.path}${f.location.startLine ? `:${f.location.startLine}` : ""}`,
      })),
    };
  });
  groups.sort((a, b) => b.top - a.top || a.label.localeCompare(b.label));
  return groups.map(({ top: _top, ...g }) => g);
}
