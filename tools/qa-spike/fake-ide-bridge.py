# SonarQube for IDE köprüsünün sözleşme-uyumlu sahte sürümü (sonarlint-core
# AnalyzeFileListRequestHandler kayıtlarından çıkarıldı). Gerçek analiz yerine
# `eval(` / `Function(` satırlarına javascript:S1523 üretir.
import json, http.server, sys, re, os
log=open(sys.argv[2],'a'); rx=re.compile(r'\b(eval|Function)\s*\(')
class H(http.server.BaseHTTPRequestHandler):
    def _h(self):
        n=int(self.headers.get('content-length') or 0); b=self.rfile.read(n).decode() if n else ''
        log.write(json.dumps({"method":self.command,"path":self.path,"body":b})+"\n"); log.flush()
        if self.path.startswith('/sonarlint/api/status'):
            o={"ideName":"Visual Studio Code","description":"repo","needsToken":False}
        elif self.path.startswith('/sonarlint/api/analysis/files'):
            f=[]
            for p in json.loads(b).get('fileAbsolutePaths',[]):
                try: lines=open(p).read().split('\n')
                except Exception: continue
                for i,l in enumerate(lines):
                    m=rx.search(l)
                    if m: f.append({"ruleKey":"javascript:S1523","message":"Make sure that this dynamic injection or execution of code is safe.","severity":"CRITICAL","filePath":p,"textRange":{"startLine":i+1,"startLineOffset":m.start(),"endLine":i+1,"endLineOffset":m.end()}})
            o={"findings":f}
        else: o={}
        out=json.dumps(o).encode()
        self.send_response(200); self.send_header('content-type','application/json'); self.send_header('content-length',str(len(out))); self.end_headers(); self.wfile.write(out)
    do_GET=_h; do_POST=_h
    def log_message(self,*a): pass
http.server.ThreadingHTTPServer(('127.0.0.1',int(sys.argv[1])),H).serve_forever()
