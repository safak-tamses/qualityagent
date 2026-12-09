# Senaryolu OpenAI-compatible upstream: yaz(eval) → final → [feedback] → yaz(düzelt) → final
import json, http.server, os, sys
# İçerik ortam değişkeniyle değiştirilebilir (ör. connected mode testi için sunucuda açık/kapalı kural).
BAD = os.environ.get("QA_BAD", "module.exports = (s) => eval(s);\n")
GOOD = os.environ.get("QA_GOOD", "module.exports = (s) => Number(s);\n")
step=[0]; log=open(sys.argv[2],'a')
def tc(i,path,content): return {"role":"assistant","content":None,"tool_calls":[{"id":i,"type":"function","function":{"name":"write_file","arguments":json.dumps({"path":path,"content":content})}}]}
class H(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        body=json.loads(self.rfile.read(int(self.headers['content-length'])))
        last=body['messages'][-1]
        log.write(json.dumps({"n":len(body['messages']),"stream":body.get("stream"),"last_role":last['role'],"last":str(last.get('content'))[:120]})+"\n"); log.flush()
        if last['role']=='user' and 'QualityAgent' in str(last.get('content')): msg=tc("t2","calc.js",GOOD)
        elif last['role']=='user': msg=tc("t1","calc.js",BAD)
        else: msg={"role":"assistant","content":"Done: calc.js written."}
        fin="tool_calls" if msg.get("tool_calls") else "stop"
        out=json.dumps({"id":"x","object":"chat.completion","created":1,"model":"m","choices":[{"index":0,"message":msg,"finish_reason":fin}],"usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2}}).encode()
        self.send_response(200); self.send_header('content-type','application/json'); self.send_header('content-length',str(len(out))); self.end_headers(); self.wfile.write(out)
    def log_message(self,*a): pass
http.server.ThreadingHTTPServer(('127.0.0.1',int(sys.argv[1])),H).serve_forever()
