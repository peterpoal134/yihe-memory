"""Local embedding worker. No credentials and no transcript logging."""
import hashlib
import json
import os
from pathlib import Path
import sys
import threading
from http.server import BaseHTTPRequestHandler, HTTPServer
from urllib.request import Request, urlopen

HERE=Path(__file__).resolve().parent
REV="4de13258303883538bd53b696b452bf8099f0858"
SPEC={
    "tokenizer.json":("tokenizer.json",17082821,"6710678b12670bc442b99edc952c4d996ae309a7020c1fa0096dd245c2faf790"),
    "model_quantized.onnx":("onnx/model_quantized.onnx",569694530,"0826f8c1ab9edf1801db86c61919d4d108e8bfc0b809ec823ad366882ff0b77d"),
}
def valid(path, name):
    _, size, digest=SPEC[name]
    if not path.is_file() or path.stat().st_size!=size:
        return False
    with path.open('rb') as f:
        return hashlib.file_digest(f,"sha256").hexdigest()==digest
def download(folder, name):
    folder.mkdir(parents=True,exist_ok=True)
    dest=folder/name
    part=folder/(name+'.part')
    path,size,_=SPEC[name]
    for host in ("huggingface.co","hf-mirror.com"):
        url=f"https://{host}/Xenova/bge-m3/resolve/{REV}/{path}"
        for retry in range(2):
            try:
                start=part.stat().st_size if part.is_file() else 0
                if start==size and valid(part,name):
                    os.replace(part,dest)
                    return
                if start>=size:
                    part.unlink()
                    start=0
                headers={"User-Agent":"Yihe-local-embedding","Accept-Encoding":"identity"}
                if start:
                    headers["Range"]=f"bytes={start}-"
                with urlopen(Request(url,headers=headers),timeout=35) as src:
                    if not src.geturl().lower().startswith("https://"):
                        raise ValueError()
                    if src.status==200:
                        start=0
                    elif src.status!=206 or not src.getheader("Content-Range","").startswith(f"bytes {start}-"):
                        raise ValueError()
                    with part.open('ab' if start else 'wb') as out:
                        while block:=src.read(1024*1024):
                            start+=len(block)
                            if start>size:
                                raise ValueError()
                            out.write(block)
                if valid(part,name):
                    os.replace(part,dest)
                    return
                if part.stat().st_size>=size:
                    part.unlink()
            except Exception:
                continue
    raise RuntimeError("download unavailable")

def locate(mode, cache):
    if mode not in ("standard","offline"):
        raise ValueError()
    bundled=HERE/'model'
    results={}
    for name in SPEC:
        if valid(bundled/name,name):
            results[name]=bundled/name
        elif mode=="offline":
            raise ValueError("offline model missing or damaged")
        elif valid(cache/name,name):
            results[name]=cache/name
        else:
            print("DOWNLOAD",flush=True)
            download(cache,name)
            results[name]=cache/name
    return results

def load(files):
    import numpy as np
    from tokenizers import Tokenizer
    import onnxruntime as ort
    tok=Tokenizer.from_file(str(files["tokenizer.json"]))
    tok.enable_truncation(max_length=512)
    tok.enable_padding(pad_id=1,pad_token="<pad>")
    opt=ort.SessionOptions()
    opt.intra_op_num_threads=3
    opt.inter_op_num_threads=1
    opt.add_session_config_entry("session.intra_op.allow_spinning","0")
    sess=ort.InferenceSession(str(files["model_quantized.onnx"]),sess_options=opt,providers=["CPUExecutionProvider"])
    types=any(x.name=="token_type_ids" for x in sess.get_inputs())
    def vectors(texts):
        tokens=tok.encode_batch(texts)
        ids=np.array([x.ids for x in tokens],dtype=np.int64)
        mask=np.array([x.attention_mask for x in tokens],dtype=np.int64)
        fields={"input_ids":ids,"attention_mask":mask}
        if types:
            fields["token_type_ids"]=np.zeros_like(ids)
        matrix=sess.run(None,fields)[0][:,0,:].astype(np.float32)
        if matrix.shape!=(len(texts),1024):
            raise ValueError()
        v=matrix/np.maximum(np.linalg.norm(matrix,axis=1,keepdims=True),1.e-10)
        if not np.all(np.isfinite(v)):
            raise ValueError()
        return v.tolist()
    vectors(["测试"])
    return vectors

class Handler(BaseHTTPRequestHandler):
    def log_message(self,*args):pass
    def setup(self):
        super().setup()
        self.connection.settimeout(4)
    def reply(self,status,value):
        data=json.dumps(value,separators=(',',':'),allow_nan=False).encode("ascii")
        self.send_response(status)
        self.send_header("Content-Type","application/json")
        self.send_header("Content-Length",str(len(data)))
        self.end_headers()
        self.wfile.write(data)
    def do_GET(self):
        if self.path=="/health":
            self.reply(200,{"status":"ok","model":"bge-m3","dim":1024})
        else:
            self.reply(404,{})
    def do_POST(self):
        try:
            if self.path!="/v1/embeddings" or self.headers.get('Origin') or self.headers.get_content_type()!="application/json":
                raise ValueError()
            n=int(self.headers['Content-Length'])
            if not (0<n<=524288):
                raise ValueError()
            data=json.loads(self.rfile.read(n))
            text=data.get('input')
            if data.get('model')!='bge-m3' or not isinstance(text,list) or not (1<=len(text)<=33):
                raise ValueError()
            if any(not isinstance(t,str) or not t.strip() or len(t.encode('utf8'))>2048 for t in text):
                raise ValueError()
            rows=self.server.vectors(text)
            self.reply(200,{"data":[{"index":i,"embedding":v} for i,v in enumerate(rows)]})
        except Exception:
            self.reply(400,{})

def watch_parent():
    # A blocking read on descriptor zero can hold the CRT lock while a DLL
    # imports. Probe the inherited lifetime pipe without consuming it.
    import ctypes
    import msvcrt
    import time
    peek=ctypes.WinDLL("kernel32",use_last_error=True).PeekNamedPipe
    peek.argtypes=[ctypes.c_void_p,ctypes.c_void_p,ctypes.c_ulong,ctypes.c_void_p,ctypes.c_void_p,ctypes.c_void_p]
    peek.restype=ctypes.c_int
    pipe=msvcrt.get_osfhandle(0)
    while peek(pipe,None,0,None,None,None):
        time.sleep(0.4)
    os._exit(0)

if __name__=="__main__":
    if len(sys.argv)!=2:
        sys.exit(2)
    threading.Thread(target=watch_parent,daemon=True).start()
    os.environ["TOKENIZERS_PARALLELISM"]="false"
    os.environ["OPENBLAS_NUM_THREADS"]="1"
    mode=(HERE/'mode.txt').read_text('ascii').strip()
    try:
        files=locate(mode,Path(sys.argv[1]))
        print("LOADING",flush=True)
        with HTTPServer(("127.0.0.1",0),Handler) as srv:
            srv.vectors=load(files)
            print("READY",srv.server_port,flush=True)
            srv.serve_forever()
    except Exception as e:
        print("FAILED",type(e).__name__,flush=True)
        sys.exit(1)
