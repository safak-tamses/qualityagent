# Agent SDK (`qualityagent-agent/v1`)

Kendi agent döngüsünü yazan ekipler, gate'i SDK ile bağlar. SDK yerel daemon'ın
[Core API](integration-contracts.md#1-yerel-core-api-v1)'si üzerinde ince bir istemcidir:

- [`sdk/python/qualityagent_agent.py`](../sdk/python/qualityagent_agent.py): Python 3.9+, bağımlılık yok.
- [`sdk/typescript/qualityagent-agent.ts`](../sdk/typescript/qualityagent-agent.ts): Node 18+, bağımlılık yok.
  Node 22.6+ `--experimental-strip-types` ile doğrudan da çalışır.

```python
from qualityagent_agent import Gate, run_with_gate

def my_agent(task: str) -> None:
    ...  # modeli çağır, depoda değişiklik yap

result = run_with_gate(my_agent, "Add a /health endpoint", cwd="/path/to/repo")
print(result.outcome, result.rounds)   # PASS 2
```

```ts
import { Gate, runWithGate } from "./qualityagent-agent";
const r = await runWithGate(async (task) => myAgent(task), "Add a /health endpoint", repo, { gate: await Gate.connect() });
```

`run_with_gate` agent'ı çalıştırır ve tur sonunda gate'i çağırır. Bulgu varsa düzeltme görevini
aynı agent'a yeni bir prompt olarak verir. Daha ince denetim için olaylar tek tek gönderilebilir:

| Çağrı | Olay | Dönüş |
|---|---|---|
| `prompt_submitted(cwd, prompt)` | `coding-agent.prompt-submitted` | Oturumu başlatır |
| `before_tool(cwd, tool, args)` | `coding-agent.tool-pre` | `deny` dönerse aracı çalıştırmayın |
| `after_tool(cwd, tool, paths)` | `coding-agent.tool-post` | — |
| `turn_completed(cwd)` | `coding-agent.turn-completed` | `allow`: durabilir; `continue`: `reason` düzeltme görevidir |

## Sözleşme

- **Adapter:** `agent-sdk` (Assisted, araç öncesi olay destekli).
  - Oturum kimliği `Gate(session_id=…)` ile verilir; verilmezse her `Gate` örneği yeni bir
    oturum açar.
  - Agent depoda çalışır; oturum snapshot-revert izolasyonuyla açılır.
- **Olay zarfı ve yanıt:** [`schemas/events/`](../schemas/events/).
  - `schemaVersion` `1.0`'dır.
  - v1 içinde alanlar yalnızca eklenir; kaldırılan ya da anlamı değişen bir alan yeni bir protokol
    sürümü (`qualityagent-agent/v2`) gerektirir.
- **Fail-closed:**
  - Daemon'a ulaşılamazsa SDK `GateError` fırlatır; değişikliği kabul etmeyin.
  - Kurum policy'si `allowedAgents` ile `agent-sdk`'yı dışlıyorsa oturum açılmaz (HTTP 403).
