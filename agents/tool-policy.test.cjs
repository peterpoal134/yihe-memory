'use strict'
const test=require('node:test'),assert=require('node:assert/strict')
const {attach,select,permitted,compatible,SMART,CHAT,FULL}=require('./tool-policy.cjs')
const {settings,plan}=require('./context-window.cjs')
const names='web_fetch web_search read edit write glob pwsh schedule_create schedule_edit schedule_view schedule_list job_list grep mcp__yihe__yihe_search search_conversation_history skill'.split(' ')
const resolve=(s,mode=SMART,prior=null)=>permitted(select(s,mode,prior),names)
const item=q=>({role:'user',source:{kind:'user'},content:[{type:'text',text:q}]})
const versions=v=>Array(4).fill(v)
function fixture(v='0.2.0',warm=true){
 const events={},opts={toolMode:SMART}
 const ctx={on:(k,h)=>{(events[k]??=[]).push(h)}}
 let tally=0
 const agent=()=>{
   const a={session:{header:{},id:String(++tally)},buildRequest(){},ctx:{tools:{
    definitions:()=>names.map(name=>({name})),
    resolve(){},
    restrict({allow}){assert.equal(a.visible,null);a.visible=allow;return ()=>{a.visible=null}}
   }},visible:null}
   return a
 }
 const api=attach(ctx,()=>opts,versions(v))
 function emit(k,...args){for(const f of events[k]||[])f(...args)}
 function start(a,turn,q){
   emit('session/event',a.session,{type:'turn/start',data:{turn}})
   emit('agent/inbox/claimed',{agent:a,message:item(q),turn})
 }
 function end(a,turn){
   api.observe(a.session,turn,(a.visible||names).map(name=>({name})),true)
   emit('session/event',a.session,{type:'turn/end',data:{turn}})
   api.end(a.session,turn,true)
   assert.equal(a.visible,null)
 }
 if(warm&&compatible(versions(v))){
   const a=agent()
   start(a,1,'初次连接')
   assert.equal(a.visible,null)
   assert.equal(api.forTurn(a.session,1).compat,1)
   end(a,1)
 }
 return {agent,start,end,api,emit,opts}
}
test('settings are backward compatible and unknown modes reset to smart',()=>{
 assert.equal(settings({turns:3}).toolMode,SMART)
 for(const k of [-1,8,undefined,1.25,'2'])assert.equal(settings({toolMode:k}).toolMode,SMART)
 for(const k of [SMART,CHAT,FULL])assert.equal(settings({toolMode:k}).toolMode,k)
})
test('everyday discussion, precise requests and omitted capabilities',()=>{
 for(const q of ['你好','最近心情如何？','午安','如何煮米饭','帮我写一首诗','今天的安排是徒步','hi','what is entropy?'])assert.deepEqual(resolve(q),[],q)
 for(const [q,name] of [['明天天气如何','web_search'],['最近的新闻','web_fetch'],['读取这个文件','read'],['edit a file','edit'],['创建 a.txt','write'],['执行命令','pwsh'],['每天提醒我','schedule_create'],['你记得上次说了什么','mcp__yihe__yihe_search']])assert.ok(resolve(q).includes(name),q)
 assert.deepEqual(resolve('我之前说过的物品叫什么'),['mcp__yihe__yihe_search'])
 assert.deepEqual(resolve('继续',SMART,select('联网查找资料')),['web_fetch','web_search'])
 for(const q of ['未知插件任务','请帮我操作这个设备','调用 MCP 接口','/task','给我发邮件','继续','帮我安排多智能体工作'])assert.equal(resolve(q),null,q)
 assert.ok(resolve('改吧',SMART,select('读一下目录')).includes('edit'))
 assert.ok(resolve('那就修改一下吧',SMART,select('看一下这个文件')).includes('edit'))
 assert.equal(resolve('hello',FULL),null)
 assert.deepEqual(resolve('联网搜索天气',CHAT),[])
 assert.equal(permitted(select('查询明天天气'),['read']),null)
})
test('incompatible builds, failed API, changed behavior and absent register leave original tools',()=>{
 assert.equal(compatible(null),false)
 assert.equal(compatible(['0.2.2','0.2.2','0.2.2','0.2.3']),false)
 for(const v of ['1.0.0','0.3.0','bad']){
   const x=fixture(v),a=x.agent();x.start(a,1,'你好');assert.equal(a.visible,null);assert.equal(x.api.forTurn(a.session,1).compat,2)
 }
 for(const how of ['throw','missing','malformed','noBuilder','stale']){
   const x=fixture(),a=x.agent()
   if(how==='throw')a.ctx.tools.restrict=()=>{throw Error('offline')}
   if(how==='missing')delete a.ctx.tools.definitions
   if(how==='malformed')a.ctx.tools.definitions=()=>null
   if(how==='noBuilder')delete a.buildRequest
   x.start(a,1,'你好')
   if(how==='stale')x.api.observe(a.session,1,[{name:'web_search'}],true)
   assert.equal(a.visible,null);assert.equal(x.api.forTurn(a.session,1).compat,2)
   x.start(a,2,'明天天气如何');assert.equal(a.visible,null)
 }
})
test('updated host requires successful observation before first filter',()=>{
 const x=fixture('0.2.3',false),a=x.agent()
 x.start(a,1,'你好');assert.equal(a.visible,null)
 x.api.end(a.session,1,false)
 x.start(a,2,'你好');assert.equal(a.visible,null);x.end(a,2)
 x.start(a,3,'你好');assert.deepEqual(a.visible,[]);x.end(a,3)
})
test('every supported host checks live requests before applying any filter',()=>{
 for(const v of ['0.2.0','0.2.4-test.1','0.2.99+fixture']){
   const x=fixture(v,false),a=x.agent()
   x.start(a,1,'你好')
   assert.equal(x.api.forTurn(a.session,1).compat,1)
   assert.equal(a.visible,null)
   x.api.observe(a.session,1,[{}],true)
   x.api.end(a.session,1,true)
   x.start(a,2,'你好')
   assert.equal(a.visible,null)
   assert.equal(x.api.forTurn(a.session,2).compat,2)
 }
})
test('non-primary agents, in-flight turns, cancellation, teardown, duplicate messages',()=>{
 const x=fixture(),a=x.agent(),b=x.agent(),child=x.agent()
 child.session.header.delegationDepth=1
 x.start(child,1,'你好');assert.equal(child.visible,null)
 x.start(a,1,'明天天气？');x.opts.toolMode=CHAT;x.start(b,1,'写一个文件')
 assert.deepEqual(a.visible,['web_fetch','web_search']);assert.deepEqual(b.visible,[])
 x.emit('session/disposed',b.session);assert.equal(b.visible,null)
 x.opts.toolMode=SMART;x.start(a,2,'你好');assert.deepEqual(a.visible,[])
 x.emit('agent/inbox/claimed',{agent:a,message:item('读取文件'),turn:2});assert.equal(a.visible,null)
 x.start(a,3,'你好');assert.deepEqual(a.visible,[])
 x.emit('dispose');assert.equal(a.visible,null)
})
test('10000 interleaved turns do not leak mode across sessions',()=>{
 const x=fixture(),a=x.agent(),b=x.agent()
 for(let i=1;i<=5000;i++){
   x.opts.toolMode=SMART;x.start(a,i,'天气如何');x.opts.toolMode=i%2?CHAT:FULL;x.start(b,i,'读取文件')
   assert.deepEqual(a.visible,['web_fetch','web_search'])
   assert.deepEqual(b.visible,i%2?[]:null)
   x.end(b,i);x.end(a,i)
 }
})
test('only typed registry changes may be projected away, never instructions or history',()=>{
 const rules={role:'developer',source:{kind:'tool-registry'},content:[{type:'text',text:'保留这条指令'}]}
 const events=[rules,...Array.from({length:1000},(_,i)=>({role:'developer',source:{kind:'tool-registry'},content:[{type:i%2?'tool-removal':'tool-addition',toolName:'read'}]})),item('午安')]
 const mem={id:'active',role:'user',source:{kind:'yihe-memory',form:'snapshot'},content:[{type:'text',text:'历史本次命中'}]}
 const v=plan(events,[],{},new Set(['yihe-memory']),mem,0)
 assert.equal(events.length,1002);assert.ok(v.messages.includes(rules));assert.equal(v.messages.length,3)
 assert.ok(v.stat.mem>0);assert.equal(v.stat.overflow,0)
})
