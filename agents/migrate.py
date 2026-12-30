"""Project selected conversations from a read-only brain.db copy into a staging database."""
from contextlib import closing, contextmanager
from collections import Counter
import ctypes as ct
import hashlib
import json
import math
import os
from pathlib import Path
import re
import secrets
import shutil
import sqlite3
import subprocess
import sys
import tempfile

BASE = Path(__file__).resolve().parents[1]
MARK = b'yihe-general-v1\n'
LOCAL = Path(os.environ['LOCALAPPDATA'])
TARGET = Path(os.environ.get('YIHE_GENERAL_DATA',LOCAL / 'YiheGeneral'))
SOURCES = ('messages','documents','ingest_keys','document_sources','document_dependencies','message_dependencies')
LIMIT = 250000


def digest(path):
    with path.open('rb') as f:
        return hashlib.file_digest(f,'sha256').hexdigest()


def regular(p):
    if p.lstat().st_file_attributes & 1024 or not (p.is_file() or p.is_dir()):
        raise ValueError('不接受链接、重解析点或特殊文件。')


def old_files(path):
    # SQLite never opens the original, even for hot journal recovery.
    result = {}
    for suffix in ('','-wal','-journal'):
        f = path.with_name(path.name+suffix)
        if suffix and not f.exists():
            continue
        regular(f)
        if not f.is_file() or f.stat().st_size > 8*1024**3:
            raise ValueError('请选择已关闭的旧版数据库文件。')
        result[suffix] = digest(f)
    return result


def snapshot(path, work):
    first = old_files(path)
    local = work/'brain.db'
    for suffix, checksum in first.items():
        f = path.with_name(path.name+suffix)
        dest = local.with_name(local.name+suffix)
        shutil.copyfile(f,dest)
        if digest(dest)!=checksum:
            raise ValueError('旧库仍在变化，请先退出旧服务。')
    if old_files(path)!=first:
        raise ValueError('旧库仍在变化，请先退出旧服务。')
    return local,first


def allowed(blob):
    try:
        m = json.loads(blob)
        return (isinstance(m,dict) and m.get('disclosure','normal')=='normal'
                and not m.get('disclosure_topics') and not m.get('source_disclosure_level')
                and m.get('import_model_policy') in (None,'allow_cloud','allow')
                and not any(m.get(x) for x in ('deleted','private','sensitive','redacted','hidden','local_only'))
                and m.get('source_kind') in (None,'user','model','assistant','conversation','imported_raw','imported_memory'))
    except (ValueError,TypeError):
        return False


def stamp(t):
    return isinstance(t,(float,int)) and math.isfinite(t) and 0 <= t < 253402300800


def setup(db):
    db.execute('PRAGMA trusted_schema=OFF')
    db.execute('PRAGMA query_only=ON')
    db.row_factory=sqlite3.Row
    tables={r[0] for r in db.execute("SELECT name FROM sqlite_master WHERE type='table' AND sql LIKE 'CREATE TABLE%'")}
    if not set(SOURCES).issubset(tables):
        raise ValueError('需要包含原话、导入记录、文档与出处信息的完整 brain.db。')
    return [r[0] for r in db.execute('SELECT DISTINCT owner FROM messages ORDER BY owner')]


def intact(db, row):
    room,mid,text = row['conversation_id'],row['id'],row['text']
    if row['role'] not in ('assistant','user') or not allowed(row['metadata']):
        return False
    if not text.strip() or '\0' in text or len(text.encode())>65536 or not stamp(row['recorded_at']):
        return False
    if not row['message_id'] or len(row['message_id'].encode())>512 or not room or len(room.encode())>512:
        return False
    if row['deleted']!=0 or row['message_db_id']!=mid or hashlib.sha256(text.encode()).hexdigest()!=row['body_hash']:
        return False
    # No promotion of derived messages whose upstream policy might change.
    if db.execute('SELECT 1 FROM message_dependencies WHERE dependent_id=? LIMIT 1',(mid,)).fetchone():
        return False
    end=0
    for r in db.execute("""SELECT s.start,s.end,d.* FROM document_sources s JOIN documents d ON s.document_id=d.id
                          WHERE s.message_id=? AND d.kind='raw' ORDER BY s.start""",(mid,)):
        if (r['owner']!=row['owner'] or r['conversation_id']!=room or r['role']!=row['role'] or
            r['status']!='active' or r['disclosure']!='normal' or not allowed(r['metadata']) or
            not 0<=r['start']<=end or not r['start']<r['end']<=len(text) or r['text']!=text[r['start']:r['end']]):
            return False
        end=max(end,r['end'])
    return end==len(text)


def project(db, output, owner, rooms):
    bank=hashlib.sha256(('owner-v1\0'+owner).encode()).hexdigest()
    stats=Counter()
    accepted={}
    size=0
    with closing(sqlite3.connect(output)) as out:
        out.executescript("""
        CREATE TABLE messages(id INTEGER PRIMARY KEY,owner,conversation_id,message_id,role,text,recorded_at);
        CREATE TABLE documents(id PRIMARY KEY,owner,conversation_id,kind,role,text,recorded_at,created_at,importance,status,disclosure,pinned);
        CREATE TABLE document_sources(document_id,message_id,start,end,PRIMARY KEY(document_id,message_id,start,end));
        CREATE TABLE document_dependencies(document_id,message_id,PRIMARY KEY(document_id,message_id));
        """)
        sql="""SELECT m.*,k.deleted,k.body_hash,k.message_db_id FROM messages m LEFT JOIN ingest_keys k
               ON k.owner=m.owner AND k.conversation_id=m.conversation_id AND k.role=m.role AND k.external_id=m.message_id
               WHERE m.owner=? ORDER BY m.id"""
        for r in db.execute(sql,(owner,)):
            if r['conversation_id'] not in rooms:
                continue
            if not intact(db,r):
                stats['skipped_originals']+=1
                continue
            size+=len(r['text'].encode())
            if len(accepted)>=LIMIT or size>128*1024**2:
                raise ValueError('超过单批安全上限，请按会话分批迁移。')
            accepted[r['id']]=(r['conversation_id'],len(r['text']))
            out.execute('INSERT INTO messages VALUES(?,?,?,?,?,?,?)',
                        (r['id'],bank,r['conversation_id'],r['message_id'],r['role'],r['text'],r['recorded_at']))
        stats['originals']=len(accepted)
        for d in db.execute("SELECT * FROM documents WHERE owner=? AND kind IN ('fact','summary') ORDER BY recorded_at,id",(owner,)):
            room=d['conversation_id']
            if room not in rooms:
                continue
            spans=list(db.execute('SELECT message_id,start,end FROM document_sources WHERE document_id=? LIMIT 1025',(d['id'],)))
            deps=[r[0] for r in db.execute('SELECT message_id FROM document_dependencies WHERE document_id=? LIMIT 1025',(d['id'],))]
            if (d['status']!='active' or d['disclosure']!='normal' or not allowed(d['metadata'])
                or not d['text'].strip() or '\0' in d['text'] or len(d['text'].encode())>4096
                or not stamp(d['recorded_at']) or not stamp(d['created_at']) or not 0<=d['importance']<=1
                or d['pinned'] not in (0,1) or not 1<=len(spans)<=1024 or not 1<=len(deps)<=1024
                or any(accepted.get(mid,(None,))[0]!=room for mid in deps)
                or any(mid not in deps or not 0<=a<b<=accepted[mid][1] for mid,a,b in spans)):
                stats['skipped_knowledge']+=1
                continue
            size+=len(d['text'].encode())
            if stats['knowledge']>=LIMIT or size>128*1024**2:
                raise ValueError('超过单批安全上限，请按会话分批迁移。')
            out.execute('INSERT INTO documents VALUES(?,?,?,?,?,?,?,?,?,?,?,?)',
                        (d['id'],bank,room,d['kind'],d['role'],d['text'],d['recorded_at'],d['created_at'],
                         d['importance'],'active','normal',d['pinned']))
            out.executemany('INSERT INTO document_sources VALUES(?,?,?,?)',[(d['id'],*s) for s in spans])
            out.executemany('INSERT INTO document_dependencies VALUES(?,?)',[(d['id'],mid) for mid in deps])
            stats['knowledge']+=1
        out.commit()
    return stats


@contextmanager
def lease(root):
    import msvcrt
    lock=root.parent/('.'+root.name+'.yihe.lock')
    if lock.exists():
        regular(lock)
    create=ct.windll.kernel32.CreateFileW
    create.restype=ct.c_void_p
    handle=create(str(lock),ct.c_uint32(0xc0000000),0,None,4,0x00200000,None)
    if handle==ct.c_void_p(-1).value:
        raise ValueError('请退出通用版服务后再迁移。')
    with os.fdopen(msvcrt.open_osfhandle(handle,os.O_BINARY | os.O_RDWR),'r+b') as f:
        pending=f.read(100)
        if pending:
            if not re.fullmatch(b'[a-f0-9]{24}',pending):
                raise ValueError('发现不完整的切换标记，请先核对数据备份。')
            previous=root.parent/(root.name+'.backup-'+pending.decode())
            if not root.exists() and previous.exists():
                regular(previous)
                if (previous/'.yihe-general').read_bytes()!=MARK:
                    raise ValueError('未找到可恢复的通用版备份。')
                previous.rename(root)
            if not root.exists() or (root/'.yihe-general').read_bytes()!=MARK:
                raise ValueError('请先核对上次迁移的备份。')
            mark(f,b'')
            raise ValueError('已恢复可启动状态。请核对控制台条数，再决定是否继续迁移。')
        yield f


def mark(f,data):
    f.seek(0)
    f.write(data)
    f.truncate()
    f.flush()
    os.fsync(f.fileno())


def inspect_tree(root):
    if not root.exists():
        return {}
    regular(root)
    if not root.is_dir():
        raise ValueError('目标目录不可用。')
    for p in root.rglob('*'):
        regular(p)
    if any(root.iterdir()) and (root/'.yihe-general').read_bytes()!=MARK:
        raise ValueError('目标不是通用版数据目录。')
    return {p.relative_to(root):digest(p) for p in root.rglob('*') if p.is_file()}


def publish(root,work,stats,source,fingerprints,lock):
    stage=work/'staged'
    old=inspect_tree(root)
    if root.exists():
        shutil.copytree(root,stage)
        if inspect_tree(stage)!=old:
            raise ValueError('暂存副本校验失败。')
    else:
        stage.mkdir()
    if not old:
        (stage/'.yihe-general').write_bytes(MARK)
    env=dict(os.environ,YIHE_GENERAL_DATA=str(stage),YIHE_GENERAL_BGE='off',YIHE_GENERAL_DERIVE_ENABLED='0')
    result=subprocess.run([str(BASE/'yihe.exe'),'load-legacy-stage'],env=env,cwd=BASE,capture_output=True,
                          timeout=3600,encoding='utf-8',errors='replace',creationflags=subprocess.CREATE_NO_WINDOW)
    expected='VERIFIED %d %d'%(stats['originals'],stats['knowledge'])
    if result.returncode or result.stdout.strip()!=expected:
        if '已存在同编号' in result.stderr or '重叠' in result.stderr:
            raise ValueError('检测到已迁移的会话。本次未写入，请只选未迁移的会话。')
        raise ValueError('重开校验未通过。本次没有切换，请核对旧库格式、重复内容与磁盘空间。')
    if old_files(source)!=fingerprints or inspect_tree(root)!=old:
        raise ValueError('数据在检查期间发生变化。请关闭相关服务再试。')
    # Create a marked empty destination for the first import so rollback
    # also has a valid target when interrupted between the two renames.
    if not old:
        root.mkdir(exist_ok=True)
        (root/'.yihe-general').write_bytes(MARK)
    key=secrets.token_hex(12)
    backup=root.parent/(root.name+'.backup-'+key)
    mark(lock,key.encode())
    try:
        root.rename(backup)
        stage.rename(root)
    except BaseException:
        if not root.exists() and backup.exists():
            backup.rename(root)
        if root.exists():
            mark(lock,b'')
        raise
    mark(lock,b'')
    return backup


def choose(options, desc):
    if not options:
        raise ValueError('没有可选的'+desc)
    if len(options)==1:
        print(desc,repr(options[0]))
        return options[0]
    for i,x in enumerate(options,1):
        print(i,repr(x))
    n=int(input('请选择'+desc+'序号 > '))
    if not 1<=n<=len(options):
        raise ValueError('序号无效。')
    return options[n-1]


def select_source():
    common=LOCAL/'MemoryBrain/profiles'
    choices=sorted(common.glob('*/data/brain.db')) if common.is_dir() else []
    for candidate in [Path.home()/'.dsh/profiles/desktop/node_modules/dsh-memory-brain/data/brain.db',BASE/'data/brain.db']:
        if candidate.is_file() and candidate not in choices:
            choices.append(candidate)
    for i,p in enumerate(choices,1):
        print(i,p)
    raw=input('输入序号或拖入已关闭的 brain.db，直接回车选择唯一候选 > ').strip().strip('"')
    if not raw and len(choices)==1:
        return choices[0]
    if raw.isdigit() and 1<=int(raw)<=len(choices):
        return choices[int(raw)-1]
    if not raw or not Path(raw).is_file():
        raise ValueError('未找到旧库。若使用旧版备份，请先解压后选择 brain.db。')
    return Path(raw).absolute()


def main():
    if not TARGET.is_absolute() or not TARGET.name:
        raise ValueError('需要独立的通用版数据目录。')
    TARGET.parent.mkdir(parents=True,exist_ok=True)
    print('请先退出旧版、通用版和 DSH。将保留旧库与通用版切换前副本。')
    with lease(TARGET) as lock:
        source=select_source()
        if source.resolve().is_relative_to(TARGET.resolve()):
            raise ValueError('请选择独立于通用版目录的旧库。')
        with tempfile.TemporaryDirectory(dir=TARGET.parent,prefix='.yihe-import-') as name:
            work=Path(name)
            copy,checks=snapshot(source,work)
            with closing(sqlite3.connect(copy)) as db:
                owner=choose(setup(db),'旧版身份')
                all_rooms=[r[0] for r in db.execute('SELECT DISTINCT conversation_id FROM messages WHERE owner=? ORDER BY conversation_id',(owner,))]
                print('此身份共有',len(all_rooms),'个会话。请只选属于本人且可供已授权智能体检索的私聊。')
                rooms=set(all_rooms) if len(all_rooms)==1 or input('全部属于本人时输入 ALL，直接回车单选 > ').strip()=='ALL' else {choose(all_rooms,'会话')}
                print('待迁移会话数',len(rooms))
                stats=project(db,work/'filtered.sqlite',owner,rooms)
            print('有效原话',stats['originals'],'知识与摘要',stats['knowledge'])
            print('仅保留在旧库的原话',stats['skipped_originals'],'知识与摘要',stats['skipped_knowledge'])
            if not stats['originals']:
                raise ValueError('未发现可安全迁移的原话。')
            print('来源',source,'\n目标',TARGET,'\n目标范围为本人私聊。获准访问此范围的客户端可读取内容。')
            if input('确认预览后输入 Y，其他输入取消 > ').strip().upper()=='Y':
                backup=publish(TARGET,work,stats,source,checks,lock)
                print('已重开核验并完成迁移。原通用版备份在',backup)
            else:
                print('已取消。')


if __name__=='__main__':
    try:
        main()
    except (EOFError,KeyboardInterrupt):
        sys.exit('已取消，请保留原库。')
    except (sqlite3.Error,KeyError,IndexError,TypeError,UnicodeError):
        sys.exit('数据库结构或记录格式不兼容，请使用含原话和文档出处的完整 brain.db。')
    except ValueError as e:
        sys.exit(str(e))
    except (OSError,subprocess.SubprocessError):
        sys.exit('文件操作未完成，请关闭相关程序并检查路径、备份和磁盘空间。')
