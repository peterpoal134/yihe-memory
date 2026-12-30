'use strict'
const test=require('node:test'), assert=require('node:assert/strict')
const {open}=require('./pending.cjs'),{createMemory}=require('./auto-memory.cjs')
const os=require('node:os'),fs=require('node:fs'),path=require('node:path'),http=require('node:http'),crypto=require('node:crypto')
const token=()=> 'yihe_'+crypto.randomBytes(32).toString('hex')
const tmp=t=>{
 const d=fs.mkdtempSync(path.join(os.tmpdir(),'yihe-write-test-'))
 t.after(()=>{if(path.dirname(d)===os.tmpdir()&&path.basename(d).startsWith('yihe-write-test-'))fs.rmSync(d,{recursive:true,force:true})})
 return d
}
const turn=i=>({session_id:'session',turn_id:'turn-'+i,user:'明天要带上绿色保温杯',assistant:'记住了，带上绿色保温杯。'})
const caps={scope:'owner',archive:true}
test('restart, batch recovery, ack loss, no copy into another grant',async t=>{
 const dir=tmp(t),archive=new Map();let offline=false,lost=true,attempts=0
 const cfg={dir,token:token(),port:12345,eligible:()=>true,post:async(k,b)=>{
   if(offline)return null
   if(k==='capabilities')return caps
   assert.equal(k,'archive-turn');attempts++
   const done=archive.has(b.turn_id);archive.set(b.turn_id,b)
   if(lost){lost=false;return null}
   return {status:done?'duplicate':'accepted'}
 }}
 const q=open(cfg);await q.flush();offline=true
 for(let i=0;i<128;i++)assert.equal(await q.put(turn(i)),'queued')
 assert.equal(q.pending(),128);q.close()
 const raw=fs.readdirSync(dir,{recursive:true}).filter(n=>n.endsWith('.pending'))
 assert.equal(raw.length,128)
 for(const f of raw){
   const txt=fs.readFileSync(path.join(dir,f),'utf8')
   assert.ok(!txt.includes('绿色保温杯')&&!txt.includes(cfg.token))
 }
 const stranger=open({...cfg,token:token()})
 offline=false;await stranger.flush()
 assert.equal(archive.size,0);stranger.close()
 const q2=open(cfg);await q2.flush()
 assert.equal(q2.pending(),128);q2.close()
 const q3=open(cfg)
 for(let i=0;i<10&&q3.pending();i++)await q3.flush()
 assert.equal(q3.pending(),0);assert.equal(archive.size,128);assert.equal(attempts,129);q3.close()
})
test('a denial retires queued writes, reauthorization does not deliver them',async t=>{
 let enabled=true;const cfg={dir:tmp(t),token:token(),port:8088,eligible:()=>true,post:async action=>{
   assert.equal(action,'capabilities')
   return enabled?caps:{scope:'owner',archive:false}
 }}
 const q=open(cfg);await q.flush();await q.put(turn(1));enabled=false;await q.flush()
 assert.equal(q.pending(),0);enabled=true;await q.flush();q.close()
})
test('adapter acknowledges a durable queue only for eligible, complete turns',async t=>{
 let ok=true;let sent=0
 const server=http.createServer(async(req,res)=>{
    for await(const chunk of req){}
    if(req.url.endsWith('/capabilities'))return res.end(JSON.stringify(caps))
    assert.ok(req.url.endsWith('/archive-turn'));sent++
    if(ok)res.end(JSON.stringify({status:'accepted'}))
    else res.writeHead(503).end()
 })
 await new Promise(r=>server.listen(0,'127.0.0.1',r));t.after(()=>server.close())
 const config={token:token(),port:server.address().port,archive:true,queueDir:tmp(t)}
 const a=createMemory(config)
 await a.flush()
 const f={user:'明天拿雨伞',assistant:'好',turnId:'hello',sessionId:'x',completed:true}
 for(const override of [{private:true},{completed:false},{user:'不要保存今天的事'},{assistant:'口令'}])assert.equal(await a.afterTurn({...f,...override}),'skipped')
 assert.equal(a.pending(),0);ok=false
 const calls=await Promise.all(Array.from({length:3000},()=>a.afterTurn(f)))
 assert.equal(calls.filter(x=>x==='queued').length,1);await a.flush();a.close()
 assert.equal(a.pending(),1)
 ok=true;const b=createMemory(config);await b.flush()
 assert.equal(b.pending(),0);assert.equal(sent,2);b.close()
})
test('damaged ciphertext cannot be replayed',async t=>{
 const dir=tmp(t);const q=open({dir,token:token(),port:1111,eligible:()=>true,post:async k=>{assert.equal(k,'capabilities');return caps}})
 await q.flush();await q.put(turn(1))
 const file=fs.readdirSync(dir,{recursive:true}).find(n=>n.endsWith('.pending'))
 fs.writeFileSync(path.join(dir,file),'broken');await q.flush()
 assert.equal(q.pending(),0);assert.equal(fs.existsSync(path.join(dir,file+'.invalid')),true);q.close()
})
