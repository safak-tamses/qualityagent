// QualityAgent VS Code eklentisi (MVP §9.2, §11; platform §20).
//
// - Core daemon'u gerekirse başlatır, oturumları ve gate kararlarını gösterir.
// - Worktree oturumunda candidate'ı multi-root klasör olarak ekler; böylece
//   SonarQube for IDE candidate dosyalarını da analiz eder (Phase 0 A2).
// - Kaydedilmemiş buffer'ları Core'a bildirir (dirty buffer → gate UNKNOWN).
// - Blocking bulguları Problems paneline yazar.
// Gate'in kendisi Core'dadır; eklenti yalnızca görünürlük ve komut yüzeyidir.
import * as cp from "child_process";
import * as crypto from "crypto";
import * as fs from "fs";
import * as path from "path";
import * as vscode from "vscode";
import { CoreClient, QualitySession, SessionView, homeDir, readRuntime } from "./client";
import * as util from "util";
import { DaemonManager } from "./daemon";
import {
  AGENT_CHOICES, AGENTS, AgentChoice, GateSwitch, HOOK_TARGETS, LLM_KEY_SECRET, adaptersFor, bufferInSync, hookInstallsFor, hookTargetFor,
  groupFindings, metricsSummary, readSwitch, serveArgs, validLlmUrl, validatorLabel, writeSwitch,
} from "./logic";
import { GatePanel, PanelMessage, PanelState } from "./panel";

const execFileP = util.promisify(cp.execFile);

const TERMINAL = new Set(["PASSED", "PROMOTED", "BLOCKED", "NEEDS_APPROVAL", "FAILED", "CANCELLED", "INTERRUPTED", "CONFLICTED"]);
const ACTIVE = (s: QualitySession) => !TERMINAL.has(s.state) || s.state === "PASSED";

let client: CoreClient;
let status: vscode.StatusBarItem;
let diagnostics: vscode.DiagnosticCollection;
let output: vscode.OutputChannel;
let panel: GatePanel;
let daemon: DaemonManager;
let extCtx: vscode.ExtensionContext;
let applying = false;
let lastError: string | undefined;
let capsCache: { at: number; sonar: PanelState["sonar"]; validators: PanelState["validators"]; tokenMissing: boolean } | undefined;
let lastDirty = "";

function cfg<T>(key: string): T {
  return vscode.workspace.getConfiguration("qualityagent").get<T>(key) as T;
}

function workspaceRoots(): string[] {
  return (vscode.workspace.workspaceFolders ?? []).map((f) => f.uri.fsPath);
}

function belongs(s: QualitySession): boolean {
  return workspaceRoots().some((r) => r === s.repoRoot || r === s.candidateRoot || r.startsWith(s.repoRoot + path.sep) || s.candidateRoot.startsWith(r));
}

function root(): string | undefined {
  return workspaceRoots()[0];
}

/** Bu pencerenin anahtarı. Dosya yoksa kapalı ve son seçilen agent. */
function currentSwitch(): Required<GateSwitch> {
  const r = root();
  const sw = r ? readSwitch(r) : undefined;
  const last = extCtx.globalState.get<AgentChoice>("lastAgent") ?? "copilot";
  return { enabled: sw?.enabled ?? false, agent: sw?.agent ?? last };
}

function desiredArgs(): string[] {
  const sw = currentSwitch();
  return serveArgs({
    agent: sw.agent, enabled: sw.enabled, llmUrl: cfg<string>("localLlm.url"), root: root(),
    llmKeySet: extCtx.globalState.get<boolean>("llmKeySet") ?? false,
  });
}

async function ensureDaemon(): Promise<boolean> {
  if (!cfg<boolean>("autoStartDaemon")) { return daemon.healthy(); }
  try { await daemon.ensure(desiredArgs()); return true; } catch (e) {
    output.appendLine((e as Error).message);
    return false;
  }
}

function isGitRepo(dir: string): boolean {
  try { cp.execFileSync("git", ["-C", dir, "rev-parse", "--show-toplevel"], { stdio: "ignore" }); return true; } catch { return false; }
}

/** `.qualityagent/` (anahtar dosyası, oturumlar) kullanıcının .gitignore'una dokunmadan yerel exclude'a girer. */
function ensureLocalExclude(dir: string) {
  try {
    const p = cp.execFileSync("git", ["-C", dir, "rev-parse", "--path-format=absolute", "--git-path", "info/exclude"], { encoding: "utf8" }).trim();
    const cur = fs.existsSync(p) ? fs.readFileSync(p, "utf8") : "";
    if (cur.split(/\r?\n/).some((l) => l.trim() === ".qualityagent/")) { return; }
    fs.mkdirSync(path.dirname(p), { recursive: true });
    fs.writeFileSync(p, cur + (cur && !cur.endsWith("\n") ? "\n" : "") + ".qualityagent/\n");
  } catch { /* git deposu değil */ }
}

/** Anahtarı uygular: hook'lar (chat + CLI), anahtar dosyası, gerekirse daemon/gateway. */
async function applyGate(next: Required<GateSwitch>) {
  const r = root();
  if (!r) { lastError = "Open a project folder first."; await updatePanel(); return; }
  applying = true;
  lastError = undefined;
  await updatePanel();
  try {
    if (next.enabled) {
      if (!isGitRepo(r)) { throw new Error("This folder is not a git repository. Use \"Initialize git\" below, then turn the gate on."); }
      if (next.agent === "local-llm" && !validLlmUrl(cfg<string>("localLlm.url") ?? "")) {
        throw new Error("Enter your Local LLM server URL above and press Save, then turn the gate on.");
      }
      ensureLocalExclude(r);
      for (const t of hookInstallsFor(next.agent)) {
        await execFileP(cfg<string>("hookBinaryPath"), ["install", t, r]);
      }
    }
    writeSwitch(r, next);
    await extCtx.globalState.update("lastAgent", next.agent);
    if (next.enabled && !(await ensureDaemon())) {
      throw new Error("QualityAgent could not start (see Output › QualityAgent).");
    }
    output.appendLine(`quality gate ${next.enabled ? "ON" : "OFF"} for ${next.agent} in ${r}`);
  } catch (e) {
    const err = e as { message: string; stderr?: string };
    lastError = (err.stderr || err.message || String(e)).trim();
    if (next.enabled) { try { writeSwitch(r, { enabled: false, agent: next.agent }); } catch { /* yoksay */ } }
  } finally {
    applying = false;
    await refresh();
  }
}

async function validatorStatus(running: boolean): Promise<{ sonar: PanelState["sonar"]; validators: PanelState["validators"]; tokenMissing: boolean }> {
  if (!running) { return { sonar: { ok: false, text: "Sonar: starts with QualityAgent" }, validators: [], tokenMissing: false }; }
  if (capsCache && Date.now() - capsCache.at < 10_000) { return capsCache; }
  let out: { sonar: PanelState["sonar"]; validators: PanelState["validators"]; tokenMissing: boolean };
  try {
    const caps = await client.capabilities();
    const validators = caps.providers.map((p) => ({
      id: p.id,
      label: validatorLabel(p.id),
      ok: p.health.status === "healthy",
      text: p.health.status === "healthy" ? "ready" : (p.health.reason ?? p.health.status),
    }));
    const p = caps.providers.find((x) => x.id === "sonarqube-ide");
    if (!p) {
      out = { sonar: { ok: false, text: "Sonar: not configured (Sonar token missing)" }, validators, tokenMissing: true };
    } else if (p.health.status === "healthy") {
      out = { sonar: { ok: true, text: "SonarQube for IDE connected" }, validators, tokenMissing: false };
    } else {
      const reason = p.health.reason ?? p.health.status;
      out = { sonar: { ok: false, text: `Sonar: ${reason}` }, validators, tokenMissing: /token|SONARQUBE_TOKEN/i.test(reason) };
    }
  } catch (e) {
    out = { sonar: { ok: false, text: `Sonar: ${(e as Error).message}` }, validators: [], tokenMissing: false };
  }
  capsCache = { at: Date.now(), ...out };
  return out;
}

async function panelState(): Promise<PanelState> {
  const r = root();
  const sw = currentSwitch();
  const problems: PanelState["problems"] = [];
  if (!r) {
    problems.push({ text: "Open a project folder to use QualityAgent." });
  } else if (!isGitRepo(r)) {
    problems.push({ text: "This folder is not a git repository (needed to undo blocked AI changes).", action: { id: "gitInit", label: "Initialize git" } });
  }
  if (!vscode.workspace.isTrusted) {
    problems.push({ text: "Trust this workspace so SonarQube for IDE can analyze it.", action: { id: "trust", label: "Manage trust" } });
  }
  if (!vscode.extensions.getExtension("sonarsource.sonarlint-vscode")) {
    problems.push({ text: "The SonarQube for IDE extension is not installed.", action: { id: "installSonar", label: "Install" } });
  }
  const running = await daemon.healthy();
  const { sonar, validators, tokenMissing } = await validatorStatus(running);
  if (tokenMissing) { problems.push({ text: "Sonar token is not set.", action: { id: "setToken", label: "Set token" } }); }
  let last: PanelState["last"];
  let metrics: string | undefined;
  if (running) {
    try { metrics = metricsSummary(await client.metrics(30)); } catch { /* eski daemon: ölçüm yok */ }
    const wanted = adaptersFor(sw.agent);
    const s = (await mySessions()).find((x) => wanted.includes(x.agent.adapter));
    if (s) {
      let v: SessionView | undefined;
      try { v = await client.session(s.id); } catch { /* yoksay */ }
      const d = v?.latestDecision;
      last = {
        state: s.state, outcome: d?.outcome, agent: s.agent.adapter,
        repairs: s.repairCount > 0 ? ` · repair ${s.repairCount}/${s.maxRepairLoops}` : "",
        groups: groupFindings(d?.blockingFindings ?? []),
      };
    }
  }
  return {
    agent: sw.agent, enabled: sw.enabled, busy: applying, error: lastError, problems,
    daemon: running ? "running" : "stopped", sonar, validators,
    llmUrl: cfg<string>("localLlm.url") ?? "", llmKeySet: extCtx.globalState.get<boolean>("llmKeySet") ?? false,
    gatewayUrl: readRuntime(homeDir(cfg<string>("home")))?.gatewayUrl, last, metrics,
  };
}

async function updatePanel() {
  try { panel.post(await panelState()); } catch (e) { output.appendLine(`panel: ${(e as Error).message}`); }
}

async function onPanelMessage(m: PanelMessage) {
  const sw = currentSwitch();
  switch (m.type) {
    case "ready": await updatePanel(); break;
    case "select": if (m.agent !== sw.agent) { await applyGate({ enabled: sw.enabled, agent: m.agent }); } break;
    case "toggle": await applyGate({ enabled: m.enabled, agent: sw.agent }); break;
    case "copy": await vscode.env.clipboard.writeText(m.text); vscode.window.setStatusBarMessage("Copied", 2000); break;
    case "saveLlm": {
      if (!validLlmUrl(m.url)) { lastError = "The Local LLM URL must start with http:// or https://"; await updatePanel(); break; }
      lastError = undefined;
      await vscode.workspace.getConfiguration("qualityagent").update("localLlm.url", m.url.trim(), vscode.ConfigurationTarget.Global);
      if (m.key) {
        const res = cp.spawnSync(cfg<string>("binaryPath"), ["secret", "set", LLM_KEY_SECRET], { input: m.key + "\n", encoding: "utf8" });
        if (res.status === 0) { await extCtx.globalState.update("llmKeySet", true); }
        else { lastError = `Could not store the API key: ${(res.stderr || res.error?.message || "").trim()}`; }
      }
      if (sw.enabled && sw.agent === "local-llm") { await applyGate(sw); } else { await updatePanel(); }
      break;
    }
    case "action":
      if (m.id === "gitInit" && root()) {
        const r = root() as string;
        try {
          cp.execFileSync("git", ["-C", r, "init", "-q"]);
          cp.execFileSync("git", ["-C", r, "-c", "user.name=QualityAgent", "-c", "user.email=qualityagent@localhost",
            "commit", "-q", "--allow-empty", "-m", "QualityAgent baseline"]);
        } catch (e) { lastError = `git init failed: ${(e as Error).message}`; }
      } else if (m.id === "trust") {
        await vscode.commands.executeCommand("workbench.trust.manage");
      } else if (m.id === "installSonar") {
        await vscode.commands.executeCommand("workbench.extensions.installExtension", "SonarSource.sonarlint-vscode");
      } else if (m.id === "setToken") {
        await vscode.commands.executeCommand("qualityagent.setSonarToken");
        capsCache = undefined;
      }
      await updatePanel();
      break;
  }
}

async function mySessions(): Promise<QualitySession[]> {
  try { return (await client.sessions(50)).filter(belongs); } catch { return []; }
}

async function currentSession(): Promise<QualitySession | undefined> {
  const list = await mySessions();
  return list.find(ACTIVE) ?? list[0];
}

async function pickSession(onlyActive = true): Promise<QualitySession | undefined> {
  const list = (await mySessions()).filter((s) => !onlyActive || ACTIVE(s) || s.state === "BLOCKED" || s.state === "CONFLICTED");
  if (list.length === 0) { vscode.window.showInformationMessage("QualityAgent: no session for this workspace."); return undefined; }
  if (list.length === 1) { return list[0]; }
  const pick = await vscode.window.showQuickPick(list.map((s) => ({ label: `${s.state} · ${s.agent.adapter}`, description: s.id, s })));
  return pick?.s;
}

function showDecision(v: SessionView) {
  diagnostics.clear();
  const d = v.latestDecision;
  if (!d || !cfg<boolean>("showIntermediateFindings")) { return; }
  const byFile = new Map<string, vscode.Diagnostic[]>();
  for (const f of d.blockingFindings) {
    const line = Math.max(0, (f.location.startLine ?? 1) - 1);
    const diag = new vscode.Diagnostic(new vscode.Range(line, 0, line, Number.MAX_SAFE_INTEGER), `${f.message} (${f.source.ruleId})`,
      ["BLOCKER", "CRITICAL"].includes(f.severity) ? vscode.DiagnosticSeverity.Error : vscode.DiagnosticSeverity.Warning);
    diag.source = `QualityAgent/${f.source.provider}`;
    const file = path.join(v.session.candidateRoot, f.location.path);
    byFile.set(file, [...(byFile.get(file) ?? []), diag]);
  }
  for (const [file, ds] of byFile) { diagnostics.set(vscode.Uri.file(file), ds); }
}

async function refresh() {
  const s = await currentSession();
  const sw = currentSwitch();
  const label = AGENTS.find((a) => a.id === sw.agent)?.label ?? sw.agent;
  if (!sw.enabled) {
    status.text = "$(circle-slash) QA: off";
    status.tooltip = "QualityAgent quality gate is OFF. Click to open the QualityAgent panel.";
  } else {
    const working = s && !TERMINAL.has(s.state) && adaptersFor(sw.agent).includes(s.agent.adapter);
    status.text = `$(shield) QA: on · ${label}${working ? " $(sync~spin)" : ""}`;
    status.tooltip = `Quality gate ON for ${label}: AI-written code is checked by Sonar and sent back for fixes. Click to open the panel.`;
  }
  if (s) { try { showDecision(await client.session(s.id)); } catch { /* sessiz */ } }
  status.show();
  await updatePanel();
  await reportDirty(s);
}

async function reportDirty(s?: QualitySession) {
  if (!s || TERMINAL.has(s.state)) { return; }
  const root = s.candidateRoot;
  // SonarQube for IDE açık BUFFER'ı analiz eder (Phase 0). Kaydedilmemiş belgeler ve diskteki içerikten
  // farklı (henüz yeniden yüklenmemiş) belgeler analiz kanıtı olarak güvenilmezdir.
  const stale = (d: vscode.TextDocument) => {
    try { return fs.readFileSync(d.uri.fsPath, "utf8") !== d.getText(); } catch { return false; }
  };
  const dirty = vscode.workspace.textDocuments
    .filter((d) => d.uri.scheme === "file" && d.uri.fsPath.startsWith(root + path.sep) && (d.isDirty || stale(d)))
    .map((d) => path.relative(root, d.uri.fsPath).split(path.sep).join("/"))
    .sort();
  const key = `${s.id}:${dirty.join(",")}`;
  if (key === lastDirty) { return; }
  lastDirty = key;
  try { await client.event(s.id, "candidate.file-changed", { dirty }); } catch { /* sonraki turda */ }
}

async function run<T>(title: string, f: () => Promise<T>): Promise<T | undefined> {
  try {
    if (!(await ensureDaemon())) { throw new Error("QualityAgent daemon is not running (see `qualityagent doctor`)"); }
    return await vscode.window.withProgress({ location: vscode.ProgressLocation.Notification, title }, f);
  } catch (e) {
    vscode.window.showErrorMessage(`QualityAgent: ${(e as Error).message}`);
    return undefined;
  } finally {
    void refresh();
  }
}

export async function activate(ctx: vscode.ExtensionContext) {
  extCtx = ctx;
  const home = homeDir(cfg<string>("home"));
  client = new CoreClient(home);
  output = vscode.window.createOutputChannel("QualityAgent");
  daemon = new DaemonManager({
    home, binary: cfg<string>("binaryPath"), log: (l) => output.appendLine(l),
    getLastArgs: () => ctx.globalState.get<string>("daemonArgs"), setLastArgs: (v) => ctx.globalState.update("daemonArgs", v),
  });
  status = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Left, 50);
  status.command = `${GatePanel.viewId}.focus`;
  diagnostics = vscode.languages.createDiagnosticCollection("qualityagent");
  panel = new GatePanel((m) => void onPanelMessage(m));
  ctx.subscriptions.push(output, status, diagnostics,
    vscode.window.registerWebviewViewProvider(GatePanel.viewId, panel, { webviewOptions: { retainContextWhenHidden: true } }));

  const cmd = (id: string, f: (...a: unknown[]) => unknown) => ctx.subscriptions.push(vscode.commands.registerCommand(id, f));

  cmd("qualityagent.refresh", () => refresh());
  cmd("qualityagent.startSession", async () => {
    const root = workspaceRoots()[0];
    if (!root) { return; }
    const adapter = await vscode.window.showQuickPick(AGENT_CHOICES.map((c) => ({ ...c })), { title: "Which agent will write the code?" });
    if (!adapter) { return; }
    // Worktree'de çalışacak Claude Code'un hook'ları candidate'a kopyalanır; önce repo kökünde kurulmalı.
    const hook = hookTargetFor(adapter.label);
    if (adapter.isolation === "worktree" && hook) {
      try {
        cp.execFileSync(cfg<string>("hookBinaryPath"), ["install", hook.arg, root], { encoding: "utf8" });
      } catch (e) {
        vscode.window.showErrorMessage(`QualityAgent: could not install ${hook.arg} hooks (${(e as Error).message}). Strict session not started.`);
        return;
      }
    }
    const v = await run("Starting quality session…", () => client.create(root, adapter.label, adapter.isolation));
    if (!v) { return; }
    vscode.window.showInformationMessage(`QualityAgent session ${v.session.id}: ${v.mode.effective} mode.`);
    if (v.session.isolation === "worktree") {
      const how = cfg<string>("openCandidate");
      const uri = vscode.Uri.file(v.session.candidateRoot);
      if (how === "addToWorkspace") {
        vscode.workspace.updateWorkspaceFolders(vscode.workspace.workspaceFolders?.length ?? 0, 0, { uri, name: `candidate (${v.session.id.slice(-6)})` });
      } else if (how === "newWindow") {
        await vscode.commands.executeCommand("vscode.openFolder", uri, { forceNewWindow: true });
      }
      const t = vscode.window.createTerminal({ name: "QualityAgent candidate", cwd: v.session.candidateRoot });
      t.show();
      t.sendText("# Start your agent here, e.g.: claude", false);
    }
  });
  cmd("qualityagent.runManaged", async () => {
    const root = workspaceRoots()[0];
    if (!root) { return; }
    const prompt = await vscode.window.showInputBox({ title: "QualityAgent Managed Agent", prompt: "Task for the agent (runs in an isolated worktree, Strict mode)", ignoreFocusOut: true });
    if (!prompt) { return; }
    const v = await run("Starting managed agent…", () => client.runManaged(root, prompt));
    if (!v) { return; }
    await vscode.window.withProgress({ location: vscode.ProgressLocation.Notification, title: "QualityAgent agent working…", cancellable: false }, async () => {
      for (;;) {
        await new Promise((r) => setTimeout(r, 1500));
        const r = await client.run(v.session.id).catch(() => undefined);
        if (!r || r.running) { continue; }
        if (r.error) { vscode.window.showErrorMessage(`QualityAgent agent: ${r.error}`); }
        else if (r.report) {
          output.appendLine(r.report.finalMessage);
          output.show(true);
          vscode.window.showInformationMessage(`QualityAgent agent: ${r.report.state} (${r.report.gateRounds} gate round(s))`);
        }
        break;
      }
    });
    void refresh();
  });
  cmd("qualityagent.validate", async () => {
    const s = await pickSession();
    if (!s) { return; }
    const r = await run("Running quality gate…", () => client.validate(s.id));
    if (!r) { return; }
    const msg = r.directive.action === "allow" ? r.directive.message ?? "ok" : r.directive.reason;
    output.appendLine(msg);
    if (r.decision?.outcome === "PASS") { vscode.window.showInformationMessage(`QualityAgent: PASS`); }
    else { vscode.window.showWarningMessage(`QualityAgent: ${r.decision?.outcome ?? ""} — see Problems / Output`); output.show(true); }
  });
  cmd("qualityagent.promote", async () => {
    const s = await pickSession();
    if (!s) { return; }
    const r = await run("Promoting verified changes…", () => client.promote(s.id));
    if (r) { vscode.window.showInformationMessage(`QualityAgent: ${r.files.length} file(s) promoted.`); }
  });
  cmd("qualityagent.override", async () => {
    const s = await pickSession();
    if (!s) { return; }
    const j = await vscode.window.showInputBox({ title: "Apply UNVERIFIED changes", prompt: "Justification (recorded in the audit log)", ignoreFocusOut: true });
    if (!j) { return; }
    const r = await run("Applying unverified changes…", () => client.promote(s.id, true, j));
    if (r) { vscode.window.showWarningMessage(`QualityAgent: override applied (${r.files.length}); audited.`); }
  });
  cmd("qualityagent.cancel", async () => {
    const s = await pickSession();
    if (!s) { return; }
    const ok = await vscode.window.showWarningMessage("Cancel this session? Unverified changes are not promoted (snapshot sessions are reverted and saved as a patch).", { modal: true }, "Cancel session");
    if (ok) { await run("Cancelling…", () => client.cancel(s.id)); }
  });
  cmd("qualityagent.showSession", async () => {
    const s = await pickSession(false);
    if (!s) { return; }
    const v = await run("Loading…", () => client.session(s.id));
    if (v) { output.clear(); output.appendLine(JSON.stringify(v, null, 2)); output.show(true); }
  });
  cmd("qualityagent.markUserEdited", async () => {
    const s = await currentSession();
    const doc = vscode.window.activeTextEditor?.document;
    if (!s || !doc) { return; }
    const rel = path.relative(s.candidateRoot, doc.uri.fsPath).split(path.sep).join("/");
    await run("Recording manual edit…", () => client.event(s.id, "candidate.file-changed", { userEdited: [rel] }));
  });
  cmd("qualityagent.installHooks", async () => {
    const root = workspaceRoots()[0];
    const pick = await vscode.window.showQuickPick(
      (Object.values(HOOK_TARGETS)).map((h) => ({ label: h.arg, description: h.file, target: h })),
      { title: "Install hooks for" },
    );
    if (!root || !pick) { return; }
    const target = pick.target;
    cp.execFile(cfg<string>("hookBinaryPath"), ["install", target.arg, root], (err, out, errOut) => {
      if (err) { vscode.window.showErrorMessage(`qa-hook: ${errOut || err.message}`); return; }
      vscode.window.showInformationMessage([out.trim(), target.note].filter(Boolean).join(" — "));
    });
  });
  // Provider kurulumu: Sonar token'ı OS kimlik deposuna yazılır (daemon oradan okur); token komut
  // satırına ya da ayar dosyasına yazılmaz, CLI'ya stdin'den verilir.
  cmd("qualityagent.setSonarToken", async () => {
    const token = await vscode.window.showInputBox({
      title: "QualityAgent: Sonar token", password: true, ignoreFocusOut: true,
      prompt: "SonarQube Server/Cloud user token (stored in the OS credential store as SONARQUBE_TOKEN)",
      validateInput: (v) => (/^[^\s"\\]+$/.test(v) ? undefined : "Token must not be empty or contain spaces, quotes or backslashes"),
    });
    if (!token) { return; }
    const res = cp.spawnSync(cfg<string>("binaryPath"), ["secret", "set", "SONARQUBE_TOKEN"], { input: token + "\n", encoding: "utf8" });
    if (res.status === 0) {
      vscode.window.showInformationMessage("QualityAgent: Sonar token stored. Run \"QualityAgent: Run Doctor\" to check the setup.");
    } else {
      vscode.window.showErrorMessage(`QualityAgent: could not store the token: ${(res.stderr || res.error?.message || "").trim()}`);
    }
  });
  cmd("qualityagent.doctor", () => {
    const t = vscode.window.createTerminal({ name: "QualityAgent doctor", cwd: workspaceRoots()[0] });
    t.show();
    t.sendText(`${cfg<string>("binaryPath")} doctor`);
  });

  let pending: NodeJS.Timeout | undefined;
  const dirtySoon = () => {
    if (pending) { clearTimeout(pending); }
    pending = setTimeout(() => void currentSession().then(reportDirty), 400);
  };
  ctx.subscriptions.push(vscode.workspace.onDidChangeTextDocument(dirtySoon), vscode.workspace.onDidSaveTextDocument(dirtySoon));
  // SonarQube for IDE, diskte yeni oluşan JS/TS/Java... dosyalarını (candidate worktree dahil) editörde
  // açılana kadar tanımaz; Core analiz için gerekenleri bildirir, bu pencerenin workspace'indekiler
  // arka planda açılır (görünür editör açılmaz). Bkz. docs/phase0-results.md.
  const announce = async () => {
    if (!cfg<boolean>("announceFilesToSonar")) { return; }
    let paths: string[] = [];
    try { paths = (await client.ideOpenRequests()).paths; } catch { return; }
    for (const p of paths) {
      const uri = vscode.Uri.file(p);
      if (!vscode.workspace.getWorkspaceFolder(uri)) { continue; }
      try { await vscode.workspace.openTextDocument(uri); } catch { /* dosya silinmiş olabilir */ }
    }
  };
  const announceTimer = setInterval(() => void announce(), 1000);
  ctx.subscriptions.push({ dispose: () => clearInterval(announceTimer) });
  // SonarQube for IDE açık belgenin BUFFER'ını analiz eder. Core, analizden önce dosyanın disk hash'ini
  // yayınlar; bu pencere kendi workspace'indeki dosyalar için buffer'ın diskle aynı olup olmadığını
  // bildirir. Agent'ın diske yazdığı dosya editörde henüz yeniden yüklenmemişse Core bekler.
  const syncClient = crypto.randomUUID();
  let syncing = false;
  const sync = async () => {
    if (syncing) { return; }
    syncing = true;
    try {
      const roots = (vscode.workspace.workspaceFolders ?? []).filter((f) => f.uri.scheme === "file").map((f) => f.uri.fsPath);
      let requests: { path: string; sha256: string }[] = [];
      try { requests = (await client.ideSync(syncClient, roots)).requests; } catch { return; }
      const acks = [];
      for (const r of requests) {
        const ack = bufferSyncAck(r.path, r.sha256);
        if (ack !== undefined) { acks.push({ path: r.path, sha256: r.sha256, inSync: ack }); }
      }
      if (acks.length) { try { await client.ideSyncAcks(acks); } catch { /* sonraki turda */ } }
    } finally { syncing = false; }
  };
  const syncTimer = setInterval(() => void sync(), 250);
  ctx.subscriptions.push({ dispose: () => clearInterval(syncTimer) });
  const timer = setInterval(() => void refresh(), 3000);
  ctx.subscriptions.push({ dispose: () => clearInterval(timer) });
  // Anahtar açıksa (önceki oturumdan) daemon'ı/gateway'i hazırla; eski binary ile çalışıyorsa yenilenir.
  if (currentSwitch().enabled) { void ensureDaemon().then(() => refresh()); } else { void refresh(); }
}

/** Buffer diskteki (verilen hash'li) içerikle aynı mı? `undefined`: bu pencereye ait değil ya da disk değişti. */
export function bufferSyncAck(p: string, sha256: string): boolean | undefined {
  const uri = vscode.Uri.file(p);
  if (!vscode.workspace.getWorkspaceFolder(uri)) { return undefined; }
  let raw: Buffer;
  try { raw = fs.readFileSync(p); } catch { return undefined; }
  const doc = vscode.workspace.textDocuments.find((d) => d.uri.scheme === "file" && d.uri.fsPath === uri.fsPath);
  return bufferInSync(raw, sha256, doc ? { isDirty: doc.isDirty, text: doc.getText() } : undefined);
}

export function deactivate() { /* daemon diğer agent'lar için çalışmaya devam eder */ }
