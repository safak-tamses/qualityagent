import * as assert from "node:assert/strict";
import * as crypto from "node:crypto";
import { test } from "node:test";
import * as fs from "node:fs";
import * as os from "node:os";
import * as path from "node:path";
import {
  AGENT_CHOICES, HOOK_TARGETS, adaptersFor, bufferInSync, groupFindings, hookInstallsFor, metricsSummary, hookTargetFor, readSwitch, serveArgs, validLlmUrl, validatorLabel, wantsGateway, writeSwitch,
} from "../logic";

const sha = (b: Buffer) => crypto.createHash("sha256").update(b).digest("hex");

test("every agent choice maps to the right isolation and hook target", () => {
  const byLabel = Object.fromEntries(AGENT_CHOICES.map((c) => [c.label, c]));
  assert.equal(byLabel["claude-code"].isolation, "worktree");
  assert.equal(byLabel["copilot-cli"].isolation, "snapshot-revert");
  assert.equal(hookTargetFor("claude-code")?.file, ".claude/settings.json");
  assert.equal(hookTargetFor("copilot-vscode")?.file, ".github/hooks/qualityagent.json");
  assert.equal(hookTargetFor("copilot-cli")?.file, ".github/hooks/qualityagent-copilot-cli.json");
  assert.equal(hookTargetFor("llm-gateway"), undefined);
});

test("copilot-cli is installable from the hook menu with its own qa-hook target", () => {
  assert.equal(HOOK_TARGETS["copilot-cli"].arg, "copilot-cli");
  assert.match(HOOK_TARGETS["copilot-cli"].note ?? "", /trusted/);
});

test("buffer sync: disk hash mismatch means the window is not responsible (undefined)", () => {
  const raw = Buffer.from("const a = 1;\n");
  assert.equal(bufferInSync(raw, sha(Buffer.from("other"))), undefined);
});

test("buffer sync: no open document means SonarQube reads disk, so in sync", () => {
  const raw = Buffer.from("x\n");
  assert.equal(bufferInSync(raw, sha(raw)), true);
});

test("buffer sync: dirty buffer is not in sync even when text matches", () => {
  const raw = Buffer.from("x\n");
  assert.equal(bufferInSync(raw, sha(raw), { isDirty: true, text: "x\n" }), false);
});

test("buffer sync: text differing from disk is not in sync", () => {
  const raw = Buffer.from("x\n");
  assert.equal(bufferInSync(raw, sha(raw), { isDirty: false, text: "y\n" }), false);
});

test("buffer sync: a BOM in the file is ignored when comparing", () => {
  const raw = Buffer.from("﻿x\n", "utf8");
  assert.equal(bufferInSync(raw, sha(raw), { isDirty: false, text: "x\n" }), true);
});

// --- basit arayüz -----------------------------------------------------------

test("switch file round-trips and ignores garbage", () => {
  const d = fs.mkdtempSync(path.join(os.tmpdir(), "qa-sw-"));
  assert.equal(readSwitch(d), undefined);
  writeSwitch(d, { enabled: true, agent: "claude" });
  assert.deepEqual(readSwitch(d), { enabled: true, agent: "claude" });
  fs.writeFileSync(path.join(d, ".qualityagent/gate.json"), "nope");
  assert.equal(readSwitch(d), undefined);
  fs.writeFileSync(path.join(d, ".qualityagent/gate.json"), '{"enabled":false,"agent":"bogus"}');
  assert.deepEqual(readSwitch(d), { enabled: false, agent: undefined });
});

test("each option installs hooks for both chat and CLI", () => {
  assert.deepEqual(hookInstallsFor("copilot"), ["copilot", "copilot-cli"]);
  assert.deepEqual(hookInstallsFor("claude"), ["claude-code"]);
  assert.deepEqual(hookInstallsFor("local-llm"), []);
  assert.deepEqual(adaptersFor("copilot"), ["copilot-vscode", "copilot-cli"]);
});

test("gateway only starts for an enabled Local LLM with a valid URL", () => {
  assert.deepEqual(serveArgs({ enabled: true, agent: "claude" }), ["serve"]);
  assert.deepEqual(serveArgs({ enabled: false, agent: "local-llm", llmUrl: "http://x/v1" }), ["serve"]);
  assert.deepEqual(serveArgs({ enabled: true, agent: "local-llm", llmUrl: "not a url" }), ["serve"]);
  const a = serveArgs({ enabled: true, agent: "local-llm", llmUrl: "http://localhost:11434/v1/", root: "/r", llmKeySet: true });
  assert.deepEqual(a, ["serve", "--gateway-upstream", "http://localhost:11434/v1", "--gateway-workspace", "/r", "--gateway-key-env", "QUALITYAGENT_LLM_API_KEY"]);
  assert.ok(wantsGateway(a));
  assert.ok(validLlmUrl("https://llm.company.local/v1"));
  assert.ok(!validLlmUrl("ftp://x"));
});

test("findings are grouped per validator, most severe first", () => {
  const f = (provider: string, ruleId: string, severity: string, line: number) =>
    ({ source: { provider, ruleId }, severity, message: ruleId, location: { path: "a.js", startLine: line } });
  const groups = groupFindings([
    f("sonarqube-ide", "javascript:S1523", "critical", 4),
    f("sast", "qa.weak-hash.js", "major", 7),
    f("secrets", "secrets:stripe-key", "blocker", 2),
    f("sonarqube-ide", "javascript:S4790", "major", 7),
    f("sonarqube-ide", "javascript:S1481", "minor", 9),
  ], 2);
  assert.deepEqual(groups.map((g) => g.provider), ["secrets", "sonarqube-ide", "sast"]);
  assert.equal(groups[0].label, "Secret detection");
  const sonar = groups[1];
  assert.equal(sonar.total, 3);
  assert.deepEqual(sonar.findings.map((x) => x.rule), ["javascript:S1523", "javascript:S4790"]);
  assert.equal(sonar.findings[0].where, "a.js:4");
  assert.equal(sonar.findings[0].severity, "CRITICAL");
  assert.equal(validatorLabel("custom"), "custom");
});

test("metrics summary is short and hidden until there is data", () => {
  assert.equal(metricsSummary(undefined), undefined);
  const base = { verifiedTurns: 0, catchRate: 0, sessionsWithFail: 0, autoFixedSessions: 0, autoFixRate: 0, avgRepairRounds: 0, topRules: [] };
  assert.equal(metricsSummary(base), undefined);
  assert.equal(
    metricsSummary({ ...base, verifiedTurns: 88, catchRate: 0.545, sessionsWithFail: 29, autoFixedSessions: 21, autoFixRate: 0.724, avgRepairRounds: 1.29, topRules: [{ rule: "javascript:S4790", count: 14 }] }),
    "88 checks · blocked 55% · fixed by the assistant 72% (21/29, avg 1.3 rounds) · top rule javascript:S4790 (14)",
  );
  assert.equal(metricsSummary({ ...base, verifiedTurns: 3, catchRate: 0 }), "3 checks · blocked 0%");
});
