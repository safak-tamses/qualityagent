"""Senaryolu OpenAI-compatible upstream: gerçek istemcilerin (Continue CLI, Cline...) gateway ile
uyumunu, şirket LLM'i olmadan test etmek için. İstemcinin yazma aracını adına göre seçer.
Akış: istem → write(eval) → final → [gateway feedback] → write(düzeltme) → final.
Kullanım: python3 scripted_client_llm.py <port> <log.jsonl> [stubborn]"""
import json, http.server, os, sys

FILE = os.environ.get("QA_FILE", "calc.js")

STUBBORN = len(sys.argv) > 3 and sys.argv[3] == "stubborn"
BAD = "module.exports = (s) => eval(s);\n"
GOOD = BAD if STUBBORN else "module.exports = (s) => Number(s);\n"
WRITERS = {"Write": ("filepath", "content"), "create_new_file": ("filepath", "contents"), "write_to_file": ("path", "content"), "write_file": ("path", "content")}


def write_call(tools, i, content, fix=False):
    if "editor" in tools:  # Cline CLI 3.x ve Cline VS Code 4.1
        args = {"path": FILE, "new_text": content, **({"old_text": BAD} if fix else {})}
        return {"role": "assistant", "content": None, "tool_calls": [
            {"id": i, "type": "function", "function": {"name": "editor", "arguments": json.dumps(args)}}]}
    if fix and "single_find_and_replace" in tools:  # Continue (VS Code): mevcut dosyayı düzenle
        args = {"filepath": FILE, "old_string": BAD.strip(), "new_string": content.strip()}
        return {"role": "assistant", "content": None, "tool_calls": [
            {"id": i, "type": "function", "function": {"name": "single_find_and_replace", "arguments": json.dumps(args)}}]}
    for name, (p, c) in WRITERS.items():
        if name in tools:
            return {"role": "assistant", "content": None, "tool_calls": [
                {"id": i, "type": "function", "function": {"name": name, "arguments": json.dumps({p: FILE, c: content})}}]}
    return {"role": "assistant", "content": "no writer tool: " + ",".join(tools)}


class H(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["content-length"])))
        tools = [t["function"]["name"] for t in body.get("tools", [])]
        last = body["messages"][-1]
        text = json.dumps(last.get("content"))
        with open(sys.argv[2], "a") as f:
            f.write(json.dumps({"n": len(body["messages"]), "last_role": last["role"], "tools": tools, "last": text[:600]}) + "\n")
        if "QualityAgent quality gate BLOCKED" in text:  # gateway feedback (user ya da completion tool sonucu)
            msg = write_call(tools, "t2", GOOD, fix=True)
        elif last["role"] == "user" and not any(m["role"] == "tool" for m in body["messages"]):
            msg = write_call(tools, "t1", BAD)
        elif "submit_and_exit" in tools:
            msg = {"role": "assistant", "content": None, "tool_calls": [{"id": "done%d" % len(body["messages"]), "type": "function", "function": {
                "name": "submit_and_exit", "arguments": json.dumps({"summary": "Wrote calc.js as requested.", "verified": True})}}]}
        else:
            msg = {"role": "assistant", "content": "Done: calc.js written."}
        fin = "tool_calls" if msg.get("tool_calls") else "stop"
        out = json.dumps({"id": "x", "object": "chat.completion", "created": 1, "model": "m",
                          "choices": [{"index": 0, "message": msg, "finish_reason": fin}],
                          "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}}).encode()
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(out)))
        self.end_headers()
        self.wfile.write(out)

    def do_GET(self):
        out = json.dumps({"object": "list", "data": [{"id": "m", "object": "model"}]}).encode()
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(out)))
        self.end_headers()
        self.wfile.write(out)

    def log_message(self, *a):
        pass


http.server.ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), H).serve_forever()
