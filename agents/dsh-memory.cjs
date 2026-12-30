'use strict'
const {randomUUID} = require('node:crypto')
const {execFile} = require('node:child_process')
const path = require('node:path')
const {createMemory} = require('./auto-memory.cjs')
const source = 'yihe-memory'
function client(config) {
  if (config.credential !== 'windows') return Promise.resolve(createMemory(config))
  const location=path.join(__dirname,'delivery')
  let previous=''
  const onArchiveState=({state,pending})=>{
    const next=JSON.stringify({state,pending})
    if(next===previous)return
    previous=next
    try{require('node:fs').writeFileSync(path.join(location,'status.json'),next,{mode:0o600})}catch{}
  }
  // Read the user-bound secret once. No credential is present in the profile,
  // process arguments, model tools, messages or diagnostic output.
  return new Promise(resolve => {
    const exe = path.join(process.env.SystemRoot, 'System32', 'WindowsPowerShell', 'v1.0', 'powershell.exe')
    const script = "Add-Type -AssemblyName System.Security; $b=[IO.File]::ReadAllBytes($env:YIHE_CREDENTIAL_FILE); [Console]::Write([Text.Encoding]::ASCII.GetString([Security.Cryptography.ProtectedData]::Unprotect($b,$null,'CurrentUser')))"
    execFile(exe,['-NoProfile','-NonInteractive','-Command',script],
      {env:{...process.env,YIHE_CREDENTIAL_FILE:path.join(__dirname,'access.dpapi')},windowsHide:true,timeout:4500,maxBuffer:2048},
      (error,out)=>{
        if(error)return resolve(null)
        try{resolve(createMemory({...config,token:out.trim(),queueDir:location,onArchiveState}))}
        catch{onArchiveState({state:'storage_error',pending:null});resolve(createMemory({...config,token:out.trim(),archive:false}))}
      })
  })
}
function body(m, assistant = false) {
  if (m?.source?.form !== undefined || !Array.isArray(m?.content)) return ''
  if (assistant ? (m.role !== 'assistant' || m.source?.kind !== 'model')
                : (m.role !== 'user' || m.source?.kind !== 'user')) return ''
  const parts = []
  for (const b of m.content) {
    if (assistant && ['thinking','reasoning','redacted-thinking'].includes(b?.type)) continue
    if (b?.type !== 'text' || typeof b.text !== 'string') return ''
    parts.push(b.text)
  }
  return parts.join('\n')
}
function primary(session) {
  const h = session?.header
  return h && typeof session.id === 'string' && h.origin !== 'subagent' && !(h.delegationDepth > 0) && !h.parentSessionId
}
exports.name = 'yihe-general-auto'
exports.inject = []
exports.apply = function apply(ctx,config = {}) {
  const active = new WeakMap()
  let memory = null
  const ready = client(config).then(c => { memory = c }).catch(() => {})
  async function warmup() {
    let alarm
    try {
      await Promise.race([ready,new Promise(resolve => { alarm = setTimeout(resolve,650) })])
    } finally { clearTimeout(alarm) }
  }
  const before = async (payload,next) => {
    const decision = await next()
    try {
      const {agent,turn,messages,signal} = payload
      const session = agent?.session
      if (!primary(session) || decision?.kind !== 'enter' || !Array.isArray(decision.messages)) return decision
      // Never re-inject an earlier turn's snippet (also after grant revocation).
      const clean = decision.messages.filter(m => m.source?.kind !== source)
      const base = clean.length === decision.messages.length ? decision : {...decision,messages:clean}
      if (signal?.aborted || !Number.isInteger(turn) || !Array.isArray(messages)) return base
      const m = messages.findLast(x => x.role === 'user' && x.source?.kind === 'user')
      const user = body(m)
      if (!m?.id || !user || !clean.some(x => x.id === m.id && body(x) === user)) return base
      const prior = active.get(session)
      if (prior?.turn === turn) {
        if (prior.turnId !== m.id) active.delete(session)
        return base
      }
      if (!memory) await warmup()
      if (!memory || signal?.aborted) return base
      const state = {sessionId:session.id,turnId:m.id,user,turn,seen:false,assistant:''}
      active.set(session,state)
      const text = await memory.beforeTurn({...state,signal})
      if (!text || signal?.aborted || active.get(session) !== state) return base
      const snapshot = {role:'user',id:randomUUID(),source:{kind:source,form:'snapshot',sections:[{name:source,text}]},content:[{type:'text',text}]}
      return {...base,messages:[...clean,snapshot]}
    } catch { return decision }
  }
  ctx.on('agent/pre-step', require('./context-window.cjs').wrap(ctx,before), {prepend:true})
  ctx.on('session/event', (session,event) => {
    try {
      const s = active.get(session)
      if (!s || !primary(session)) return
      const data = event?.data
      if (event.type === 'user/message' && data?.source?.kind === 'user') {
        if (data.id !== s.turnId || body(data) !== s.user) active.delete(session)
        else s.seen = true
      } else if (event.type === 'assistant/message' && data?.turn === s.turn) {
        s.assistant = data.interrupted ? '' : body(data.message,true)
      } else if (event.type === 'turn/end') {
        active.delete(session)
        if (s.seen && s.assistant && data?.turn === s.turn && data?.reason?.kind === 'completed') {
          void memory.afterTurn({...s,completed:true}).catch(() => {})
        }
      }
    } catch { active.delete(session) }
  })
  ctx.on('session/disposed', session => active.delete(session))
  ctx.on('dispose',()=>{void ready.then(()=>memory?.close())})
}
