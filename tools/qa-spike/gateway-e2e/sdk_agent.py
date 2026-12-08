# Continue/Cline benzeri minimal agent döngüsü, resmi openai SDK ile (streaming).
import json, sys, os, openai
repo, stream = sys.argv[1], sys.argv[2] == "stream"
c = openai.OpenAI(base_url="http://127.0.0.1:18787/v1", api_key="x", default_headers={"x-qualityagent-cwd": repo}, timeout=120)
tools=[{"type":"function","function":{"name":"write_file","parameters":{"type":"object","properties":{"path":{"type":"string"},"content":{"type":"string"}}}}}]
msgs=[{"role":"system","content":"You are a coding agent."},{"role":"user","content":"Write calc.js"}]
for turn in range(6):
    if stream:
        content, calls = "", {}
        for ch in c.chat.completions.create(model="m", messages=msgs, tools=tools, stream=True):
            if not ch.choices: continue
            d = ch.choices[0].delta
            content += d.content or ""
            for t in d.tool_calls or []:
                e = calls.setdefault(t.index, {"id": "", "name": "", "args": ""})
                e["id"] = t.id or e["id"]; e["name"] = (t.function.name or e["name"]) if t.function else e["name"]; e["args"] += (t.function.arguments or "") if t.function else ""
        calls = [calls[k] for k in sorted(calls)]
    else:
        m = c.chat.completions.create(model="m", messages=msgs, tools=tools).choices[0].message
        content = m.content or ""; calls = [{"id": t.id, "name": t.function.name, "args": t.function.arguments} for t in (m.tool_calls or [])]
    if not calls:
        print("FINAL:", content.replace("\n", " ")[:300]); break
    msgs.append({"role":"assistant","content":None,"tool_calls":[{"id":x["id"],"type":"function","function":{"name":x["name"],"arguments":x["args"]}} for x in calls]})
    for x in calls:
        a = json.loads(x["args"]); open(os.path.join(repo, a["path"]), "w").write(a["content"])
        print("TOOL write_file", a["path"], "->", a["content"].strip())
        msgs.append({"role":"tool","tool_call_id":x["id"],"content":"ok"})
