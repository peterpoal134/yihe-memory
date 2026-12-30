"""Assemble local Windows zip files from a clean build. Never crawl user data."""
import argparse, os, subprocess
import hashlib
from pathlib import Path
from tempfile import TemporaryDirectory
from zipfile import ZipFile, ZIP_DEFLATED, ZIP_STORED
import runpy
from runtime import prepare

ROOT=Path(__file__).resolve().parents[1]
TOOLS={'启动忆核':'start','查看状态':'status','停止忆核':'stop'}
SPEC=runpy.run_path(str(ROOT/'bge/provider.py'))['SPEC']

def pack(out, cache, crt, binaries, model=None):
    out.mkdir(parents=True,exist_ok=True)
    with TemporaryDirectory() as tmp:
        compiler=Path(os.environ['SystemRoot'])/'Microsoft.NET/Framework64/v4.0.30319/csc.exe'
        panel=Path(tmp)/'忆核用量.exe'
        subprocess.run([str(compiler),'/nologo','/target:winexe','/codepage:65001','/optimize+','/debug-','/warnaserror+','/reference:System.Web.Extensions.dll','/out:'+str(panel),str(ROOT/'agents/TokenPanel.cs')],check=True)
        dest=Path(tmp)/'runtime'
        prepare(dest,cache,crt)
        for mode in ('standard','offline'):
            if mode=='offline' and not model:continue
            label='标准版' if mode=='standard' else '离线完整版'
            path=out/('忆核大脑-'+label+'-Windows.zip')
            with ZipFile(path,'x',compression=ZIP_DEFLATED,compresslevel=5) as z:
                at='忆核大脑/'
                z.write(ROOT/'LICENSE',at+'LICENSE')
                z.write(panel,at+'忆核用量.exe')
                for name in ('yihe.exe','yihe-launch.exe'):
                    z.write(binaries/name,at+name)
                for name,action in TOOLS.items():
                    command='@echo off\r\nchcp 65001 >nul\r\n"%~dp0yihe-launch.exe" '+action+'\r\n'
                    command+=('pause' if action=='status' else 'if errorlevel 1 pause')+'\r\n'
                    z.writestr(at+name+'.cmd',command.encode('ascii'))
                z.writestr(at+'bge/mode.txt',mode+'\n')
                z.write(ROOT/'bge/provider.py',at+'bge/provider.py')
                for f in sorted(dest.rglob('*')):
                    if f.is_file():z.write(f,at+'bge/runtime/'+f.relative_to(dest).as_posix())
                for n in ('bge-license.txt','tokenizers-license.txt','rust-std.txt','说明.md'):
                    z.write(ROOT/'licenses'/n,at+'licenses/'+n)
                for name in ('接入自动记忆.cmd','迁移旧版记忆.cmd'):
                    z.write(ROOT/name,at+name)
                for name in ('智能体接入.md','openapi.json','auto-memory.cjs','dsh-memory.cjs','context-window.cjs','tool-policy.cjs','pending.cjs','setup.py','migrate.py'):
                    z.write(ROOT/'agents'/name,at+'agents/'+name)
                docs=(ROOT/'docs'/'guide.md').read_text('utf-8')
                docs=docs.replace('# 忆核大脑 · 使用手册','忆核大脑 · '+label).replace('### ','').replace('## ','').replace(chr(96),'')
                docs=docs.replace('../agents/', 'agents/').replace('../licenses/', 'licenses/').replace('../LICENSE', 'LICENSE')
                z.writestr(at+'使用说明.txt',docs.replace('\n','\r\n').encode('utf-8-sig'))
                if mode=='offline':
                    for name,(_,size,sha) in SPEC.items():
                        file=model/name
                        with file.open('rb') as f:
                            if file.stat().st_size!=size or hashlib.file_digest(f,'sha256').hexdigest()!=sha:
                                raise ValueError('Model integrity check failed')
                        z.write(file,at+'bge/model/'+name,compress_type=ZIP_STORED if name.endswith('.onnx') else ZIP_DEFLATED)
            print(path.name,path.stat().st_size,flush=True)
if __name__=='__main__':
    p=argparse.ArgumentParser()
    for key in ('out','cache','crt'):
        p.add_argument('--'+key,required=True,type=Path)
    p.add_argument('--model',type=Path)
    p.add_argument('--binaries',type=Path,default=ROOT/'target/release')
    pack(**vars(p.parse_args()))
