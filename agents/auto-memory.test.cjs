'use strict'
const {test} = require('node:test')
const assert = require('node:assert/strict')
const http = require('node:http')
const {randomBytes} = require('node:crypto')
const {setTimeout: wait} = require('node:timers/promises')
const {createMemory} = require('./auto-memory.cjs')
const adapter = require('./dsh-memory.cjs')

async function fixture(t) {
  const seen = []
  const token = 'yihe_' + randomBytes(32).toString('hex')
  const server = http.createServer(async (req,res) => {
    assert.equal(req.headers.authorization,'Bearer ' + token)
    let s = ''
    req.setEncoding('utf8')
    for await (const b of req) s += b
    const body = JSON.parse(s)
    seen.push({path:req.url.split('/').at(-1),body})
    if (body.query === '延迟') return
    if (body.query === '错误') return res.writeHead(403).end('{}')
    if (body.query === '空') return res.end('{"status":"insufficient"}')
    if (body.query === '损坏') return res.end('{')
    if (body.query) return res.end(JSON.stringify({status:'candidates',
      memories:Array.from({length:6},(_,i)=>({source:'用户',text:'记录'+i}))}))
    res.end('{"status":"accepted"}')
  })
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve))
  t.after(()=>server.close())
  const config = {token,port:server.address().port,recall:true,archive:true}
  return {seen,config,host:createMemory(config)}
}
const sample = {sessionId:'one',turnId:'abc',user:'我有哪些书？',assistant:'有文学类。',completed:true}

test('repeated hooks issue one bounded read and one complete write',async t => {
  const {seen,host} = await fixture(t)
  const reads = await Promise.all(Array.from({length:5000},()=>host.beforeTurn(sample)))
  assert.equal(reads.filter(Boolean).length,1)
  assert.match(reads[0],/记录2/)
  assert.doesNotMatch(reads[0],/记录3/)
  const writes = await Promise.all(Array.from({length:5000},()=>host.afterTurn(sample)))
  assert.equal(writes.filter(s=>s==='accepted').length,1)
  assert.deepEqual(seen.map(x=>x.path),['auto-search','archive-turn'])
  assert.equal(await host.afterTurn({...sample,sessionId:'two'}),'accepted')
})
test('private input, commands, secrets, oversized and interrupted pairs stay out',async t=>{
  const {seen,host} = await fixture(t)
  for (const user of ['不要记这段话','我的密码是测试值','/reset','【环境】','甲'.repeat(12000),'']) {
    assert.equal(await host.beforeTurn({...sample,user}),'')
    assert.equal(await host.afterTurn({...sample,user}),'skipped')
  }
  assert.equal(await host.afterTurn({...sample,private:true}),'skipped')
  assert.equal(await host.afterTurn({...sample,completed:false}),'skipped')
  assert.equal(await host.afterTurn({...sample,assistant:'密钥已写入。'}),'skipped')
  assert.equal(seen.length,0)
})
test('timeouts, revoked access and malformed replies never trigger another step',async t=>{
  const {seen,host} = await fixture(t)
  const start = Date.now()
  for (const [index,user] of ['错误','空','损坏','延迟'].entries()) {
    for (let j=0;j<10;j++) assert.equal(await host.beforeTurn({...sample,user,turnId:'msg'+index}),'')
  }
  assert.equal(seen.length,4)
  assert.ok(Date.now()-start<2400)
})
test('DSH only accepts primary human input and a completed visible reply',async t=>{
  const {config,seen} = await fixture(t)
  const events={}
  adapter.apply({on:(name,cb)=>{
    const prev=events[name]
    events[name]=prev ? (...args)=>{prev(...args);return cb(...args)} : cb
  }},config)
  const session={id:'one',header:{}}, agent={session}
  const step = events['agent/pre-step'], emit = (type,data)=>events['session/event'](session,{type,data})
  const input = {id:'question',role:'user',source:{kind:'user'},content:[{type:'text',text:'之前的计划呢'}]}
  async function enter(turn, m=input) {
    const messages=[m]
    return step({turn,agent,messages},async()=>({kind:'enter',messages}))
  }
  session.header.origin='subagent'
  assert.equal((await enter(1)).messages.length,1)
  session.header={}
  assert.equal((await enter(2,{...input,content:[{type:'image'}]})).messages.length,1)
  const first=await enter(3)
  assert.equal(first.messages.length,1) // No recognized DSH request builder in this test host.
  assert.equal((await enter(3)).messages.length,1)
  emit('user/message',input)
  const answer={role:'assistant',source:{kind:'model'},content:[{type:'thinking',text:'internal'},{type:'text',text:'周四开会。'}]}
  emit('assistant/message',{turn:3,message:answer})
  emit('turn/end',{turn:3,reason:{kind:'completed'}})
  emit('turn/end',{turn:3,reason:{kind:'completed'}})
  for (const turn of [4,5,6,7]){
    const m={...input,id:'q'+turn}
    await enter(turn,m)
    emit('user/message',m)
    emit('assistant/message',{turn,interrupted:turn===4,message:turn===5?{...answer,content:[{type:'tool-call'}]}:answer})
    if (turn===7) emit('user/message',input)
    emit('turn/end',{turn,reason:{kind:turn===6?'aborted':'completed'}})
  }
  await wait(80)
  const saved=seen.filter(x=>x.path==='archive-turn')
  assert.equal(saved.length,1)
  assert.deepEqual(saved[0].body,{session_id:'one',turn_id:'question',user:'之前的计划呢',assistant:'周四开会。'})
  assert.equal(seen.filter(x=>x.path==='auto-search').length,5)
})

const {plan,consume,settings,meter,weight}=require('./context-window.cjs')
const line=(txt,role='user',source={kind:role==='user'?'user':'model'})=>Object.freeze({role,source,content:[{type:'text',text:txt}]})
const memory=(id,text)=>({...line(text,'user',{kind:'yihe-memory',form:'snapshot'}),id})
const project=(r,cfg={},fresh=null,tools=[])=>plan(r,tools,cfg,new Set(['yihe-memory']),fresh,0)
test('remove all prior snapshots on reopen, limit complete turns and never edit the archive',()=>{
  const rows=[line('mandatory','system',{kind:'system'})]
  for(let n=0;n<1000;n++)rows.push(line('第'+n+'件样品定在周三发出。'),memory('s'+n,'旧资料'+n),line('记录完毕。','assistant'))
  rows.push(line('最后的样品怎么安排？'))
  const raw=JSON.stringify(rows)
  const fresh=memory('new','请按周三确认。')
  const a=project(rows,{},fresh)
  assert.equal(a.stat.removed,1000)
  assert.equal(a.stat.kept,6)
  assert.ok(a.stat.summary>0&&a.stat.summary<=720)
  assert.equal(a.messages.filter(x=>x.source.kind==='yihe-memory').length,1)
  assert.equal(a.messages[0],rows[0])
  assert.equal(JSON.stringify(rows),raw)
  assert.doesNotMatch(JSON.stringify(a.messages),/旧资料/)
  const closed=project(rows,{turns:1,summary:0})
  assert.deepEqual(closed.messages,[rows[0],rows.at(-1)])
  assert.equal(closed.stat.mem,0)
})
test('retain current tool-call ids, elide historical recall text and prune long text',()=>{
  const call=id=>({role:'assistant',source:{kind:'model'},content:[{type:'tool-call',id,name:'mcp__yihe__yihe_search',arguments:'{}'}]})
  const res=(id,text)=>({...line(text,'tool',{kind:'tool',callId:id}),toolCallId:id})
  const response=res('now','开头'+('📗'.repeat(10000))+'结尾')
  const input=[line('第一条'),call('old'),res('old','历史私有结果'),line('先前答复。','assistant'),line('下一条'),call('now'),response]
  const a=project(input,{budget:2048,summary:0,tool:512})
  assert.equal(a.messages.at(-1).toolCallId,'now')
  assert.equal(a.messages.at(-2),input.at(-2))
  assert.doesNotMatch(JSON.stringify(a.messages),/历史私有结果|\uFFFD/)
  assert.match(a.messages.at(-1).content[0].text,/开头[\s\S]*结尾/)
  assert.ok(a.stat.mem>0&&a.stat.mem<=512&&a.stat.overflow===0)
  assert.ok(weight(response)>20000)
  const b=project(input,{turns:1,summary:0})
  assert.deepEqual(b.messages.filter(x=>x.role==='tool').map(x=>x.toolCallId),['now'])
})
test('mandatory input over budget is surfaced, never re-run or replaced by a partial instruction',()=>{
  const current=line('必须完整保留'.repeat(600))
  const a=project([line('较早的内容'),line('既往信息','assistant'),current],{budget:2048})
  assert.deepEqual(a.messages,[current])
  assert.ok(a.stat.overflow>0)
  assert.equal(a.stat.summary,0)
  assert.equal(settings({budget:200000,turns:0}).budget,8192)
})
test('usage totals include cache exactly once and missing usage remains unknown',()=>{
  const stats={measured:0,unknown:0,input:0,output:0,cached:0}
  consume(stats,{inputTokens:31,outputTokens:12,cacheReadTokens:80,cacheWriteTokens:15})
  consume(stats,{inputTokens:42,outputTokens:20})
  consume(stats,null)
  assert.deepEqual(stats,{measured:2,unknown:1,input:168,output:32,cached:80})
})
test('summary skips private pairs, old reminders, tools and hidden blocks',()=>{
  const r=project([line('我的密码需要保护。'),line('隔离的回复','assistant'),line('决定选择竹制收纳盒。'),
    {role:'assistant',source:{kind:'model'},content:[{type:'thinking',text:'隐藏的内容'}]},line('请问现在的进度？')],{turns:1})
  const text=JSON.stringify(r.messages)
  assert.match(text,/竹制收纳盒/)
  assert.doesNotMatch(text,/密码|隔离的回复|隐藏的内容/)
})
test('the panel reads capped settings and stores numerical observations only', t=>{
  const fs=require('node:fs'),path=require('node:path'),os=require('node:os')
  const folder=fs.mkdtempSync(path.join(os.tmpdir(),'yihe-stats-'))
  const file=path.join(folder,'context-policy.json'),results=path.join(folder,'context-usage.json')
  t.after(()=>{for(const p of [file,results])fs.rmSync(p,{force:true});fs.rmdirSync(folder)})
  fs.writeFileSync(file,JSON.stringify({budget:4096,turns:4,summary:0}))
  const m=meter(folder)
  assert.equal(m.options().turns,4)
  for(let i=1;i<=1000;i++)m.push({turn:i,steps:1,before:6000,after:1024})
  m.flush()
  const {records}=JSON.parse(fs.readFileSync(results))
  assert.equal(records.length,180)
  assert.equal(records.at(-1).turn,1000)
  assert.ok(records.every(r=>Object.values(r).every(x=>typeof x==='number')))
})

test('query extraction preserves subject and attributes after a comma',async t=>{
  const {seen,host}=await fixture(t)
  const user='请再核对一次，之前说下次出差要带什么颜色的雨伞？'
  await host.beforeTurn({...sample,user})
  assert.equal(seen.length,1)
  assert.match(seen[0].body.query,/出差.*颜色.*雨伞/u)
})

test('one completed lookup hides that read tool only for this question, including empty replies',()=>{
  const read='mcp__yihe__yihe_search'
  const call={role:'assistant',content:[{type:'tool-call',name:read,id:'new',arguments:'{}'}]}
  const defs=Object.freeze([{name:read},{name:'yihe_remember'},{name:'other'}])
  const packet={status:'insufficient',memories:[]}
  const result={...line(JSON.stringify(packet),'tool',{kind:'tool',callId:'new'}),toolCallId:'new'}
  const round=[line('这次有依据吗'),call,result]
  for(let i=0;i<2000;i++){
    const one=project(round,{},null,defs)
    assert.deepEqual(one.tools,defs.slice(1))
    assert.match(one.messages.at(-1).content[0].text,/未查到依据/)
    assert.equal(one.messages.at(-1).toolCallId,'new')
  }
  assert.equal(project([...round,line('答复','assistant'),line('下一次查询')],{},null,defs).tools,defs)
  assert.equal(project(round.slice(0,-1),{},null,defs).tools,defs)
  assert.equal(defs.length,3)
  assert.equal(project([line('查询')],{},memory('a','有新依据'),defs).tools.length,2)
})
test('bound attributed evidence without stitching the head and tail of different turns',()=>{
  const call={role:'assistant',content:[{type:'tool-call',name:'yihe_search',id:'ref',arguments:'{}'}]}
  const packet={status:'candidates',memories:[
    {part:'A',source:'本人私聊 · 用户',text:'我妹妹先提议周五。'},
    {part:'A',source:'本人私聊 · 助手',text:'我记下你的提议了。'},
    {part:'A',source:'本人私聊 · 用户',text:'更正，改成下周二。'},
    {part:'B',source:'本人私聊 · 用户',text:'无关头部'+'超长'.repeat(4000)+'无关尾部'}]}
  const result={...line(JSON.stringify(packet),'tool'),toolCallId:'ref'}
  const original=JSON.stringify(result)
  const one=project([line('谁提议、最后约在哪天'),call,result],{memory:560,tool:560})
  const last=one.messages.at(-1)
  assert.ok(weight(last)<=560)
  const list=JSON.parse(last.content[0].text.split('\n')[1])
  assert.equal(list.length,3)
  assert.deepEqual(list.map(r=>r[0]),['A·用户说','A·原助手说','A·用户说'])
  const view=project([line('最后约了哪天'),call,result],{memory:560,tool:560}).messages.at(-1)
  assert.deepEqual(JSON.parse(view.content[0].text.split('\n')[1]).map(r=>r[0]),['A用户','A助手','A用户'])
  assert.equal(list[2][1],packet.memories[2].text)
  assert.equal(JSON.stringify(result),original)
})



test('request words do not outweigh the subject and the attribute in repeated lookups',async t=>{
  const {seen,host}=await fixture(t)
  const previous='我以前怎么问过“能帮我找找雾松图册放在哪本相簿”的？'
  const negation='没有寄到哪家门店？'
  for (const [i,user] of ['能帮我找找雾松图册放在哪本相簿？',previous,negation,'能量表收在哪个柜子？'].entries())
    await host.beforeTurn({...sample,user,turnId:'query-'+i})
  assert.deepEqual(seen.map(r=>r.body.query),['雾松图册 放在 相簿',previous,'没有寄到哪家门店','能量表 收在 柜子'])
})
