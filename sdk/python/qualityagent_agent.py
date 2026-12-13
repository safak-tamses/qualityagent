"""QualityAgent Agent SDK (Python, qualityagent-agent/v1).

Kendi agent döngüsünü yazan ekipler için gate istemcisi. Bağımlılığı yoktur (yalnızca standart
kütüphane). Yerel daemon'a (`qualityagent serve`) `~/.qualityagent/runtime.json`'daki port ve
token ile bağlanır.

    from qualityagent_agent import Gate, run_with_gate

    gate = Gate.connect()
    result = run_with_gate(my_agent, "Add a /health endpoint", cwd="/path/to/repo", gate=gate)
    print(result.outcome, result.rounds)

`my_agent(prompt)` depoda değişiklik yapan herhangi bir çağrılabilir nesnedir. Tur sonunda gate
çalışır; bulgu varsa düzeltme görevi aynı agent'a yeni bir prompt olarak verilir.

Sözleşme: docs/agent-sdk.md. Şemalar: schemas/events/.
"""

from __future__ import annotations

import json
import os
import urllib.error
import urllib.request
import uuid
from dataclasses import dataclass, field
from datetime import datetime, timezone
from pathlib import Path
from typing import Any, Callable, Optional

PROTOCOL = "qualityagent-agent/v1"
SCHEMA_VERSION = "1.0"
ADAPTER = "agent-sdk"
__version__ = "1.0.0"


class GateError(RuntimeError):
    """Daemon'a ulaşılamadı ya da istek reddedildi. Gate'e ulaşılamıyorsa değişikliği kabul etmeyin."""


@dataclass
class Directive:
    """Gate kararı: `allow` (agent durabilir), `continue` (reason yeni tur girdisidir), `deny` (aracı çalıştırma)."""

    action: str
    message: Optional[str] = None
    reason: Optional[str] = None
    outcome: Optional[str] = None
    raw: dict = field(default_factory=dict)

    @property
    def allowed(self) -> bool:
        return self.action == "allow"


def _home() -> Path:
    h = os.environ.get("QUALITYAGENT_HOME")
    return Path(h) if h else Path.home() / ".qualityagent"


def _now() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.%f000Z")


class Gate:
    def __init__(self, port: int, token: str, *, session_id: Optional[str] = None, agent_version: Optional[str] = None, timeout: float = 600.0):
        self.base = f"http://127.0.0.1:{port}/v1"
        self.token = token
        self.session_id = session_id or f"sdk-{uuid.uuid4()}"
        self.agent_version = agent_version
        self.timeout = timeout

    @classmethod
    def connect(cls, home: Optional[os.PathLike] = None, **kw: Any) -> "Gate":
        path = Path(home) if home else _home()
        try:
            info = json.loads((path / "runtime.json").read_text())
        except FileNotFoundError as e:
            raise GateError(f"QualityAgent daemon is not running ({path / 'runtime.json'} not found); start it with `qualityagent serve`") from e
        return cls(int(info["port"]), info["token"], **kw)

    def _request(self, method: str, path: str, body: Optional[dict] = None) -> dict:
        data = json.dumps(body).encode() if body is not None else None
        req = urllib.request.Request(self.base + path, data=data, method=method, headers={"Authorization": f"Bearer {self.token}", "Content-Type": "application/json"})
        try:
            with urllib.request.urlopen(req, timeout=self.timeout) as r:
                return json.loads(r.read() or b"{}")
        except urllib.error.HTTPError as e:
            text = e.read().decode(errors="replace")
            try:
                text = json.loads(text).get("error", text)
            except ValueError:
                pass
            raise GateError(f"{method} {path}: HTTP {e.code}: {text}") from e
        except urllib.error.URLError as e:
            raise GateError(f"{method} {path}: {e.reason}") from e

    def event(self, event_type: str, cwd: os.PathLike, payload: Optional[dict] = None, *, stop_hook_active: bool = False) -> Directive:
        envelope = {
            "eventId": f"evt_{uuid.uuid4().hex}",
            "eventType": event_type,
            "schemaVersion": SCHEMA_VERSION,
            "occurredAt": _now(),
            "correlationId": f"cor_{uuid.uuid4().hex}",
            "source": {"type": "coding-agent-adapter", "id": ADAPTER, **({"version": self.agent_version} if self.agent_version else {})},
            "payload": payload or {},
        }
        r = self._request("POST", "/adapter-events", {
            "adapter": ADAPTER,
            "externalSessionId": self.session_id,
            "cwd": str(Path(cwd).resolve()),
            "event": envelope,
            "stopHookActive": stop_hook_active,
        })
        d = r.get("directive") or {}
        return Directive(d.get("action", "allow"), d.get("message"), d.get("reason"), (r.get("decision") or {}).get("outcome"), r)

    def prompt_submitted(self, cwd: os.PathLike, prompt: str) -> Directive:
        return self.event("coding-agent.prompt-submitted", cwd, {"prompt": prompt})

    def before_tool(self, cwd: os.PathLike, tool: str, arguments: Optional[dict] = None) -> Directive:
        return self.event("coding-agent.tool-pre", cwd, {"tool": tool, "arguments": arguments or {}})

    def after_tool(self, cwd: os.PathLike, tool: str, paths: Optional[list] = None) -> Directive:
        return self.event("coding-agent.tool-post", cwd, {"tool": tool, "paths": paths or []})

    def turn_completed(self, cwd: os.PathLike, *, stop_hook_active: bool = False) -> Directive:
        """Tur sonu: gate çalışır. `continue` dönerse `reason` agent'a verilecek düzeltme görevidir."""
        return self.event("coding-agent.turn-completed", cwd, {}, stop_hook_active=stop_hook_active)


@dataclass
class Result:
    outcome: Optional[str]
    rounds: int
    directive: Directive


def run_with_gate(agent: Callable[[str], Any], prompt: str, cwd: os.PathLike, *, gate: Optional[Gate] = None, max_rounds: int = 5) -> Result:
    """Agent'ı çalıştırır; gate düzeltme isterse görevi aynı agent'a verir. Gate'in döngü sınırı da geçerlidir."""
    gate = gate or Gate.connect()
    gate.prompt_submitted(cwd, prompt)
    task = prompt
    for rounds in range(1, max_rounds + 1):
        agent(task)
        d = gate.turn_completed(cwd, stop_hook_active=rounds > 1)
        if d.action != "continue":
            return Result(d.outcome, rounds, d)
        task = d.reason or ""
    return Result(d.outcome, max_rounds, d)
