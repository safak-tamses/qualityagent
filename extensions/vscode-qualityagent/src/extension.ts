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

const TERMINAL = new Set(["PASSED", "PROMOTED", "BLOCKED", "NEEDS_APPROVAL", "FAILED", "CANCELLED", "INTERRUPTED", "CONFLICTED"]);
const ACTIVE = (s: QualitySession) => !TERMINAL.has(s.state) || s.state === "PASSED";

let client: CoreClient;
let status: vscode.StatusBarItem;
let diagnostics: vscode.DiagnosticCollection;
let output: vscode.OutputChannel;
let tree: SessionTree;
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

async function ensureDaemon(): Promise<boolean> {
  try { await client.health(); return true; } catch { /* başlatmayı dene */ }
  if (!cfg<boolean>("autoStartDaemon")) { return false; }
  const env = { ...process.env, QUALITYAGENT_HOME: homeDir(cfg<string>("home")) };
  try {
    const child = cp.spawn(cfg<string>("binaryPath"), ["serve"], { detached: true, stdio: "ignore", env });
    child.on("error", (e) => output.appendLine(`daemon start failed: ${e.message}`));
    child.unref();
  } catch (e) {
    output.appendLine(`daemon start failed: ${e}`);
    return false;
  }
  for (let i = 0; i < 40; i++) {
    await new Promise((r) => setTimeout(r, 250));
    try { await client.health(); return true; } catch { /* bekle */ }
  }
  return false;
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
  if (!readRuntime(homeDir(cfg<string>("home")))) {
    status.text = "$(shield) QA: offline";
    status.tooltip = "QualityAgent daemon is not running";
  } else if (!s) {
    status.text = "$(shield) QA: idle";
    status.tooltip = "No quality session for this workspace";
  } else {
    const icon = s.state === "PROMOTED" || s.state === "PASSED" ? "$(pass)" : s.state === "BLOCKED" || s.state === "CONFLICTED" ? "$(error)" : "$(sync~spin)";
    const loops = s.repairCount > 0 ? ` ${s.repairCount}/${s.maxRepairLoops}` : "";
    status.text = `${icon} QA: ${s.state.toLowerCase()}${loops}`;
    status.tooltip = `${s.agent.adapter} · ${s.enforcement} · ${s.isolation}\n${s.id}`;
    try { showDecision(await client.session(s.id)); } catch { /* sessiz */ }
  }
  status.show();
  tree.refresh();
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

class SessionTree implements vscode.TreeDataProvider<vscode.TreeItem> {
  private readonly emitter = new vscode.EventEmitter<void>();
  readonly onDidChangeTreeData = this.emitter.event;
  refresh() { this.emitter.fire(); }
  getTreeItem(e: vscode.TreeItem) { return e; }
  async getChildren(e?: vscode.TreeItem): Promise<vscode.TreeItem[]> {
    if (!e) {
      return (await mySessions()).slice(0, 15).map((s) => {
        const it = new vscode.TreeItem(`${s.state} · ${s.agent.adapter}`, vscode.TreeItemCollapsibleState.Collapsed);
        it.description = `${s.enforcement} · ${s.isolation}`;
        it.tooltip = `${s.id}\n${s.candidateRoot}`;
        it.id = s.id;
        it.contextValue = "session";
        return it;
      });
    }
    if (!e.id) { return []; }
    const v = await client.session(e.id);
    const items: vscode.TreeItem[] = [];
    if (v.mode.missingForStrict.length) {
      items.push(new vscode.TreeItem(`strict needs: ${v.mode.missingForStrict.join(", ")}`));
    }
    if (v.latestDecision) {
      items.push(new vscode.TreeItem(`gate: ${v.latestDecision.outcome}`));
      for (const f of v.latestDecision.blockingFindings) {
        const it = new vscode.TreeItem(`${f.location.path}:${f.location.startLine ?? 0} ${f.message}`);
        it.description = f.source.ruleId;
        it.command = { command: "vscode.open", title: "Open", arguments: [vscode.Uri.file(path.join(v.session.candidateRoot, f.location.path)),
          { selection: new vscode.Range(Math.max(0, (f.location.startLine ?? 1) - 1), 0, Math.max(0, (f.location.startLine ?? 1) - 1), 0) }] };
        items.push(it);
      }
    }
    if (v.candidatePatch) { items.push(new vscode.TreeItem(`saved patch: ${v.candidatePatch}`)); }
    return items;
  }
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
  client = new CoreClient(homeDir(cfg<string>("home")));
  output = vscode.window.createOutputChannel("QualityAgent");
  status = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Left, 50);
  status.command = "qualityagent.showSession";
  diagnostics = vscode.languages.createDiagnosticCollection("qualityagent");
  tree = new SessionTree();
  ctx.subscriptions.push(output, status, diagnostics, vscode.window.registerTreeDataProvider("qualityagent.sessions", tree));

  const cmd = (id: string, f: (...a: unknown[]) => unknown) => ctx.subscriptions.push(vscode.commands.registerCommand(id, f));

  cmd("qualityagent.refresh", () => refresh());
  cmd("qualityagent.startSession", async () => {
    const root = workspaceRoots()[0];
    if (!root) { return; }
    const adapter = await vscode.window.showQuickPick([
      { label: "claude-code", description: "Claude Code in an isolated candidate worktree (Strict)", isolation: "worktree" },
      { label: "copilot-vscode", description: "GitHub Copilot in this workspace, snapshot + revert (Assisted)", isolation: "snapshot-revert" },
      { label: "llm-gateway", description: "OpenAI-compatible client through the LLM gateway (Assisted)", isolation: "snapshot-revert" },
      { label: "ide-manual", description: "Validate my own changes on demand", isolation: "snapshot-revert" },
    ], { title: "Which agent will write the code?" });
    if (!adapter) { return; }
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
    const target = await vscode.window.showQuickPick(["claude-code", "copilot"], { title: "Install hooks for" });
    if (!root || !target) { return; }
    cp.execFile(cfg<string>("hookBinaryPath"), ["install", target, root], (err, out, errOut) => {
      if (err) { vscode.window.showErrorMessage(`qa-hook: ${errOut || err.message}`); } else { vscode.window.showInformationMessage(out.trim()); }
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
  void ensureDaemon().then(() => refresh());
}

/** Buffer diskteki (verilen hash'li) içerikle aynı mı? `undefined`: bu pencereye ait değil ya da disk değişti. */
export function bufferSyncAck(p: string, sha256: string): boolean | undefined {
  const uri = vscode.Uri.file(p);
  if (!vscode.workspace.getWorkspaceFolder(uri)) { return undefined; }
  let raw: Buffer;
  try { raw = fs.readFileSync(p); } catch { return undefined; }
  if (crypto.createHash("sha256").update(raw).digest("hex") !== sha256) { return undefined; }
  const doc = vscode.workspace.textDocuments.find((d) => d.uri.scheme === "file" && d.uri.fsPath === uri.fsPath);
  // Açık değilse SonarQube for IDE diski okur.
  if (!doc) { return true; }
  return !doc.isDirty && raw.toString("utf8").replace(/^\uFEFF/, "") === doc.getText();
}

export function deactivate() { /* daemon diğer agent'lar için çalışmaya devam eder */ }
