// Basit arayüz: üç seçenek (Copilot / Claude / Local LLM) + Quality Gate anahtarı.
// Anahtar açıkken seçilen agent'ın bu IDE'de (chat ya da CLI) ürettiği her kod doğrulayıcılardan
// (SonarQube for IDE, secret taraması, SAST) geçer;
// bulgu varsa agent'a geri gönderilir ve düzeltmesi beklenir. Kapalıyken hiçbir şey engellenmez.
import * as crypto from "crypto";
import * as vscode from "vscode";
import { AgentChoice, AGENTS, FindingGroup, isAgent } from "./logic";

export interface PanelState {
  agent: AgentChoice;
  enabled: boolean;
  busy: boolean;
  error?: string;
  /** Kullanıcının çözmesi gereken kurulum eksikleri (git deposu yok, Sonar eklentisi yok…). */
  problems: { text: string; action?: { id: string; label: string } }[];
  daemon: "running" | "stopped";
  sonar: { ok: boolean; text: string };
  /** Kayıtlı doğrulayıcılar (Sonar, secret taraması, SAST…) ve sağlık durumları. */
  validators: { id: string; label: string; ok: boolean; text: string }[];
  llmUrl: string;
  llmKeySet: boolean;
  gatewayUrl?: string;
  last?: { state: string; outcome?: string; groups: FindingGroup[]; repairs: string; agent: string };
  /** Son 30 günün özeti (`qualityagent metrics`). */
  metrics?: string;
}

export type PanelMessage =
  | { type: "ready" }
  | { type: "select"; agent: AgentChoice }
  | { type: "toggle"; enabled: boolean }
  | { type: "saveLlm"; url: string; key?: string }
  | { type: "action"; id: string }
  | { type: "copy"; text: string };

export class GatePanel implements vscode.WebviewViewProvider {
  static readonly viewId = "qualityagent.panel";
  private view?: vscode.WebviewView;

  constructor(private readonly onMessage: (m: PanelMessage) => void) {}

  resolveWebviewView(view: vscode.WebviewView): void {
    this.view = view;
    view.webview.options = { enableScripts: true };
    view.webview.html = html(crypto.randomBytes(16).toString("base64"));
    view.webview.onDidReceiveMessage((m: PanelMessage) => {
      if (m?.type === "select" && !isAgent(m.agent)) { return; }
      this.onMessage(m);
    });
    view.onDidChangeVisibility(() => { if (view.visible) { this.onMessage({ type: "ready" }); } });
  }

  post(state: PanelState): void {
    void this.view?.webview.postMessage({ type: "state", state });
  }
}

function html(nonce: string): string {
  const cards = AGENTS.map((a) => `
      <label class="card" data-agent="${a.id}">
        <input type="radio" name="agent" value="${a.id}">
        <span class="title">${a.label}</span>
        <span class="detail">${a.detail}</span>
      </label>`).join("");
  return `<!DOCTYPE html>
<html lang="en"><head><meta charset="UTF-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'nonce-${nonce}'; script-src 'nonce-${nonce}';">
<style nonce="${nonce}">
  body { font-family: var(--vscode-font-family); font-size: var(--vscode-font-size); color: var(--vscode-foreground); padding: 8px 12px; }
  h3 { font-size: 11px; text-transform: uppercase; letter-spacing: .04em; color: var(--vscode-descriptionForeground); margin: 14px 0 6px; font-weight: 600; }
  .card { display: grid; grid-template-columns: 18px 1fr; column-gap: 6px; padding: 8px; margin-bottom: 6px; border: 1px solid var(--vscode-panel-border, var(--vscode-widget-border, #8884)); border-radius: 4px; cursor: pointer; }
  .card:hover { background: var(--vscode-list-hoverBackground); }
  .card.selected { border-color: var(--vscode-focusBorder); background: var(--vscode-list-inactiveSelectionBackground); }
  .card input { grid-row: span 2; margin: 2px 0 0; }
  .card .title { font-weight: 600; }
  .card .detail { color: var(--vscode-descriptionForeground); font-size: 12px; }
  .switch { display: flex; align-items: center; justify-content: space-between; padding: 10px 8px; border: 1px solid var(--vscode-panel-border, var(--vscode-widget-border, #8884)); border-radius: 4px; }
  .switch .label { font-weight: 600; }
  .switch .sub { display: block; font-weight: normal; color: var(--vscode-descriptionForeground); font-size: 12px; }
  .toggle { position: relative; width: 40px; height: 22px; flex: none; }
  .toggle input { opacity: 0; width: 0; height: 0; }
  .slider { position: absolute; inset: 0; background: var(--vscode-input-background); border: 1px solid var(--vscode-input-border, #8886); border-radius: 22px; cursor: pointer; transition: .15s; }
  .slider:before { content: ""; position: absolute; height: 16px; width: 16px; left: 2px; top: 2px; background: var(--vscode-descriptionForeground); border-radius: 50%; transition: .15s; }
  .toggle input:checked + .slider { background: var(--vscode-button-background); border-color: var(--vscode-button-background); }
  .toggle input:checked + .slider:before { transform: translateX(18px); background: var(--vscode-button-foreground); }
  .toggle input:disabled + .slider { opacity: .5; cursor: default; }
  .row { display: flex; gap: 6px; align-items: baseline; margin: 3px 0; }
  .dot { width: 8px; height: 8px; border-radius: 50%; display: inline-block; flex: none; }
  .ok { background: var(--vscode-testing-iconPassed, #3c3); } .bad { background: var(--vscode-testing-iconFailed, #e44); } .idle { background: var(--vscode-descriptionForeground); }
  .muted { color: var(--vscode-descriptionForeground); }
  .error, .problem { color: var(--vscode-errorForeground); margin: 6px 0; }
  .problem button, .llm button { margin-left: 4px; }
  input[type=text], input[type=password] { width: 100%; box-sizing: border-box; margin: 3px 0 6px; padding: 4px; background: var(--vscode-input-background); color: var(--vscode-input-foreground); border: 1px solid var(--vscode-input-border, #8886); }
  button { background: var(--vscode-button-background); color: var(--vscode-button-foreground); border: none; padding: 4px 10px; cursor: pointer; border-radius: 2px; }
  button.secondary { background: var(--vscode-button-secondaryBackground); color: var(--vscode-button-secondaryForeground); }
  code { font-family: var(--vscode-editor-font-family); }
  ul { margin: 4px 0; padding-left: 16px; } li { margin: 2px 0; }
  .hidden { display: none; }
  .group { margin-top: 8px; }
  .sev { font-size: 10px; font-weight: 600; color: var(--vscode-descriptionForeground); }
</style></head>
<body>
  <h3>AI assistant</h3>
  <div id="cards">${cards}</div>

  <div id="llm" class="llm hidden">
    <h3>Local LLM</h3>
    <div class="muted">OpenAI-compatible server URL (with <code>/v1</code>)</div>
    <input id="llmUrl" type="text" placeholder="http://localhost:11434/v1">
    <div class="muted">API key (optional, stored in the OS credential store)</div>
    <input id="llmKey" type="password" placeholder="leave empty to keep">
    <button id="saveLlm" class="secondary">Save</button>
    <div id="gateway" class="muted hidden" style="margin-top:6px"></div>
  </div>

  <h3>Quality gate</h3>
  <div class="switch">
    <span class="label">Quality Gate <span id="onoff" class="sub"></span></span>
    <label class="toggle"><input id="toggle" type="checkbox"><span class="slider"></span></label>
  </div>
  <div id="busy" class="muted hidden" style="margin-top:6px">Applying…</div>
  <div id="error" class="error hidden"></div>
  <div id="problems"></div>

  <h3>Status</h3>
  <div class="row"><span id="dDaemon" class="dot idle"></span><span id="tDaemon"></span></div>
  <div id="validators"></div>
  <div id="last"></div>
  <div id="metrics" class="muted hidden" style="margin-top:8px"></div>

<script nonce="${nonce}">
  const vscode = acquireVsCodeApi();
  const $ = (id) => document.getElementById(id);
  let state;
  document.querySelectorAll('input[name=agent]').forEach((r) => r.addEventListener('change', () => vscode.postMessage({ type: 'select', agent: r.value })));
  $('toggle').addEventListener('change', (e) => vscode.postMessage({ type: 'toggle', enabled: e.target.checked }));
  $('saveLlm').addEventListener('click', () => { vscode.postMessage({ type: 'saveLlm', url: $('llmUrl').value, key: $('llmKey').value || undefined }); $('llmKey').value = ''; });
  const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
  window.addEventListener('message', (ev) => {
    if (ev.data?.type !== 'state') { return; }
    state = ev.data.state;
    document.querySelectorAll('.card').forEach((c) => {
      const on = c.dataset.agent === state.agent;
      c.classList.toggle('selected', on);
      c.querySelector('input').checked = on;
      c.querySelector('input').disabled = state.busy;
    });
    $('toggle').checked = state.enabled;
    $('toggle').disabled = state.busy;
    $('onoff').textContent = state.enabled ? 'ON — AI code is checked by the validators and fixed by the assistant' : 'OFF — nothing is checked';
    $('busy').classList.toggle('hidden', !state.busy);
    $('error').classList.toggle('hidden', !state.error);
    $('error').textContent = state.error || '';
    $('problems').innerHTML = state.problems.map((p, i) => '<div class="problem">⚠ ' + esc(p.text) + (p.action ? ' <button class="secondary" data-action="' + esc(p.action.id) + '">' + esc(p.action.label) + '</button>' : '') + '</div>').join('');
    $('problems').querySelectorAll('button[data-action]').forEach((b) => b.addEventListener('click', () => vscode.postMessage({ type: 'action', id: b.dataset.action })));
    const llm = state.agent === 'local-llm';
    $('llm').classList.toggle('hidden', !llm);
    if (llm && document.activeElement !== $('llmUrl')) { $('llmUrl').value = state.llmUrl || ''; }
    $('llmKey').placeholder = state.llmKeySet ? 'saved — leave empty to keep' : 'optional';
    const gw = state.gatewayUrl && llm && state.enabled;
    $('gateway').classList.toggle('hidden', !gw);
    if (gw) { $('gateway').innerHTML = 'Set your client\\'s base URL to <code>' + esc(state.gatewayUrl) + '</code> <button class="secondary" id="copyGw">Copy</button>'; $('copyGw').onclick = () => vscode.postMessage({ type: 'copy', text: state.gatewayUrl }); }
    $('dDaemon').className = 'dot ' + (state.daemon === 'running' ? 'ok' : 'idle');
    $('tDaemon').textContent = state.daemon === 'running' ? 'QualityAgent running' : 'QualityAgent stopped';
    const vs = state.validators.length ? state.validators : [{ label: 'Validators', ok: false, text: state.sonar.text, idle: state.daemon !== 'running' }];
    $('validators').innerHTML = vs.map((v) => '<div class="row"><span class="dot ' + (v.ok ? 'ok' : (v.idle ? 'idle' : 'bad')) + '"></span><span>' + esc(v.label) + ' <span class="muted">' + esc(v.text) + '</span></span></div>').join('');
    $('metrics').classList.toggle('hidden', !state.metrics);
    $('metrics').textContent = state.metrics ? 'Last 30 days: ' + state.metrics : '';
    const l = state.last;
    if (!l) { $('last').innerHTML = '<div class="muted" style="margin-top:6px">No AI changes checked yet.</div>'; return; }
    const icon = (l.outcome === 'PASS' || l.outcome === 'WAIVED') ? 'ok' : (l.outcome === 'FAIL' || l.outcome === 'UNKNOWN' ? 'bad' : 'idle');
    let h = '<div class="row" style="margin-top:6px"><span class="dot ' + icon + '"></span><span>Last check (' + esc(l.agent) + '): <b>' + esc(l.outcome || l.state) + '</b> · ' + esc(l.state.toLowerCase()) + esc(l.repairs) + '</span></div>';
    for (const g of l.groups) {
      h += '<div class="group"><b>' + esc(g.label) + '</b> <span class="muted">' + g.total + ' blocking</span></div>';
      h += '<ul>' + g.findings.map((f) => '<li><span class="sev">' + esc(f.severity) + '</span> <code>' + esc(f.rule) + '</code> ' + esc(f.message) + ' <span class="muted">' + esc(f.where) + '</span></li>').join('') + '</ul>';
      if (g.total > g.findings.length) { h += '<div class="muted">… ' + (g.total - g.findings.length) + ' more</div>'; }
    }
    $('last').innerHTML = h;
  });
  vscode.postMessage({ type: 'ready' });
</script>
</body></html>`;
}
