"""Per-user Windows setup. No host files are patched except the user's opt-in YAML entry."""
import ctypes as ct
import getpass
import http.client
import json
import os
from pathlib import Path
import re
import secrets
import sys

HERE = Path(__file__).resolve().parent
BEGIN = '# >>> yihe-general-auto'
END = '# <<< yihe-general-auto'


def protect(token):
    class Blob(ct.Structure):
        _fields_ = [('length', ct.c_uint32), ('data', ct.c_void_p)]
    b = ct.create_string_buffer(token.encode('ascii'))
    source = Blob(len(token), ct.addressof(b))
    out = Blob()
    if not ct.windll.crypt32.CryptProtectData(ct.byref(source), None, None, None, None, 1, ct.byref(out)):
        raise ValueError('当前账户无法保护凭证。')
    try:
        return ct.string_at(out.data, out.length)
    finally:
        ct.windll.kernel32.LocalFree(ct.c_void_p(out.data))


def check(port, token):
    if not re.fullmatch(r'yihe_[0-9a-f]{64}',token) or not 1 <= port <= 65535:
        raise ValueError('请核对独立令牌和端口。')
    c = http.client.HTTPConnection('127.0.0.1', port, timeout=3)
    try:
        c.request('POST','/v1/adapter/agent/capabilities',b'{}',
                  {'Authorization':'Bearer '+token, 'Content-Type':'application/json','Connection':'close'})
        r = c.getresponse()
        if r.status != 200:
            raise ValueError('授权未通过，请检查令牌。')
        caps = json.loads(r.read(4096))
        if not caps.get('automatic') and not caps.get('archive'):
            raise ValueError('请先在控制台为本令牌开启自动查询或自动保存。')
        return caps
    finally:
        c.close()


def plan(yaml, home, port=None):
    if not yaml.parent.is_dir() or yaml.is_symlink():
        raise ValueError('未找到桌面配置目录，请先启动过一次 DSH，再完全退出。')
    prior = yaml.read_bytes() if yaml.exists() else None
    raw = (prior or b'').decode('utf-8')
    base = raw
    if BEGIN in raw or END in raw:
        if raw.count(BEGIN)!=1 or raw.count(END)!=1:
            raise ValueError('自动记忆配置有重复或残缺，请人工核对备份。')
        prefix, block = raw.split(BEGIN)
        block, tail = block.split(END)
        if not re.fullmatch(r"\r?\n- insert:\r?\n    - id: yihe-general-auto\r?\n      name: '[^\r\n]+'\r?\n      config: \{port: \d+, credential: windows, recall: true, archive: true\}\r?\n",block):
            raise ValueError('自动记忆段已被手动改动，停止写入。')
        base = prefix + re.sub(r'^\r?\n','',tail,count=1)
    if port is None:
        if raw == base:
            raise ValueError('没有找到本助手管理的配置段。')
        return prior,base.encode('utf-8')
    if re.search(r'(?mi)^\s*(?!#)[^\r\n#]*(?:dsh-memory-brain|yihe-general-auto|/dsh-memory\.cjs)',base):
        raise ValueError('检测到其他记忆接入。请先核对并停用重复的自动归档插件。')
    content = [s for s in base.lstrip('\ufeff').splitlines() if s.strip() and not s.lstrip().startswith('#')]
    if any(s.strip() in ('---','...') for s in content) or (content and not content[0].startswith('- ')):
        raise ValueError('该配置并非常规 DSH 补丁列表，已保持原状。')
    name = (home / 'dsh-memory.cjs').as_posix().replace("'","''")
    if '\n' in name or '\r' in name:
        raise ValueError('安装路径不支持换行。')
    nl = '\r\n' if '\r\n' in base else '\n'
    if base and not base.endswith('\n'):
        base += nl
    block = nl.join([BEGIN, '- insert:', '    - id: yihe-general-auto', "      name: '"+name+"'",
                     '      config: {port: %d, credential: windows, recall: true, archive: true}' % port,END,''])
    return prior,(base+block).encode('utf-8')


def replace_file(dest, body):
    temp = dest.with_name(dest.name+'.'+secrets.token_hex(8)+'.part')
    with temp.open('xb') as f:
        f.write(body)
        f.flush()
        os.fsync(f.fileno())
    os.replace(temp,dest)


def install(yaml, home, port=None, token=None):
    prior,updated = plan(yaml,home,port)
    if home.exists() and (not home.is_dir() or home.lstat().st_file_attributes & 1024):
        raise ValueError('接入目录无效。')
    home.mkdir(parents=True, exist_ok=True)
    secret = home/'access.dpapi'
    updates = {}
    if token is not None:
        updates = {home/n:(HERE/n).read_bytes() for n in ('auto-memory.cjs','dsh-memory.cjs','context-window.cjs','tool-policy.cjs','pending.cjs')}
        updates[secret] = protect(token)
    if prior is not None and prior != updated:
        backup = yaml.with_name(yaml.name+'.yihe-'+secrets.token_hex(6)+'.bak')
        with backup.open('xb') as f:
            f.write(prior)
        print('原配置备份在',backup)
    versions = {}
    try:
        for dest,data in updates.items():
            versions[dest] = dest.read_bytes() if dest.exists() else None
            replace_file(dest,data)
        if prior != (yaml.read_bytes() if yaml.exists() else None):
            raise ValueError('配置在安装期间变化，请退出 DSH 后重试。')
        if prior != updated:
            replace_file(yaml,updated)
    except BaseException:
        for dest,data in versions.items():
            if data is None:
                dest.unlink(missing_ok=True)
            else:
                replace_file(dest,data)
        raise
    if port is None:
        secret.unlink(missing_ok=True)


def main():
    yaml = Path.home()/'.dsh/profiles/desktop/cordis.patch.yml'
    home = Path(os.environ['LOCALAPPDATA'])/'YiheGeneralAdapter'
    print('请先完全退出 DSH。当前配置文件为',yaml)
    print('输入 1 安装或更新，输入 2 移除自动接入，直接回车取消。')
    action = input('选择 > ').strip()
    if action == '2':
        install(yaml,home)
        print('已移除自动接入和本地凭证。可在控制台撤销对应令牌。原有记忆保留。')
    elif action == '1':
        port = int(input('请输入忆核端口，默认 47638 > ').strip() or '47638')
        plan(yaml,home,port)
        token = getpass.getpass('请粘贴控制台生成的独立令牌，输入时不显示 > ').strip()
        caps = check(port,token)
        print('身份',caps['name'],'范围', '包含本人可披露私聊' if caps['scope']=='owner' else '仅共享区')
        print('查询', '开启' if caps.get('automatic') else '关闭', '问答归档','开启' if caps.get('archive') else '关闭')
        print('将接入桌面主会话。在线模型可能看到召回内容。归档的对话可供有权读取本人私聊的客户端检索。')
        if input('确认后输入 Y > ').strip().upper() == 'Y':
            install(yaml,home,port,token)
            print('接入已完成。下次启动 DSH 生效。')


if __name__ == '__main__':
    try:
        main()
    except (EOFError,KeyboardInterrupt):
        sys.exit('已取消。')
    except ValueError as e:
        sys.exit(str(e))
    except Exception:
        sys.exit('连接或文件操作失败，请确认服务状态、端口和文件权限。')
