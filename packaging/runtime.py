"""Construct a dedicated Windows x64 runtime from verified redistributables."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import urllib.request
from zipfile import ZipFile

def prepare(out, cache, crt):
    out.mkdir(parents=True, exist_ok=True)
    cache.mkdir(parents=True, exist_ok=True)
    spec = json.loads(Path(__file__).with_suffix('.json').read_text('utf-8'))
    for name, (url, sha) in spec.items():
        path = cache / name
        if not path.is_file():
            with urllib.request.urlopen(url, timeout=90) as response, path.open('xb') as stream:
                shutil.copyfileobj(response, stream)
        if hashlib.sha256(path.read_bytes()).hexdigest() != sha:
            raise ValueError('Package hash mismatch: ' + name)
        with ZipFile(path) as z:
            for item in z.namelist():
                if item.endswith('/') or '/tests/' in item or '/__pycache__/' in item:
                    continue
                if name.endswith('.whl') and not item.startswith(('numpy/', 'numpy.libs/', 'onnxruntime/capi/', 'tokenizers/')):
                    if not (item.startswith('onnxruntime/') and item.split('/')[-1] in (
                            '__init__.py', 'LICENSE', 'ThirdPartyNotices.txt', 'Privacy.md')) and not item.endswith(('LICENSE.txt','LICENSE')):
                        continue
                z.extract(item, out)
    for lib in ('msvcp140', 'msvcp140_1', 'msvcp140_2', 'msvcp140_atomic_wait', 'msvcp140_codecvt_ids', 'vcruntime140', 'vcruntime140_1'):
        source=crt/(lib+'.dll')
        shutil.copyfile(source, out/source.name)
    (out/'python311._pth').write_text("python311.zip\n.\n",encoding='ascii')
if __name__ == '__main__':
    args=argparse.ArgumentParser()
    for option in ('output','cache','crt'):
        args.add_argument('--'+option,type=Path,required=True)
    opts=args.parse_args()
    prepare(opts.output,opts.cache,opts.crt)
