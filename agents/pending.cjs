'use strict'
// Durable local delivery of allowed completed turns only. The server commits a pair
// atomically and verifies (grant, session, turn) on every replay. No inference.
const fs=require('node:fs'),path=require('node:path'),crypto=require('node:crypto')
const serial=x=>Buffer.from(JSON.stringify(x),'utf8')
const MAX=512
const name=/^[a-f0-9]{64}\.pending$/
exports.open=function({dir,token,port,post,eligible,onState}) {
  if(!path.isAbsolute(dir)||!/^yihe_[\da-f]{64}$/.test(token)||!Number.isInteger(port)||port<1||port>65535) throw Error('Invalid local archive configuration')
  // DSH stores the random grant protected by Windows. Separate grants and ports
  // never share a key, replay cursor or destination. Keep the key off disk.
  const key=crypto.hkdfSync('sha256',Buffer.from(token),Buffer.from(String(port)),Buffer.from('yihe:pending-turn:v1'),32)
  const uid=parts=>crypto.createHmac('sha256',key).update(serial(parts)).digest('hex')
  const folder=path.join(dir,uid(['grant']))
  fs.mkdirSync(folder,{recursive:true,mode:0o700})
  if(fs.lstatSync(folder).isSymbolicLink())throw Error('invalid archive path')
  const itemName=t=>uid(['turn',t.session_id,t.turn_id])+'.pending'
  const list=()=>fs.readdirSync(folder).filter(n=>name.test(n))
  const mark=state=>{try{onState?.({state,pending:list().length})}catch{}}
  const permit=path.join(folder,'authorized')
  const marker=uid(['enabled'])
  let stopped=false,enabled=false,timer=null,current=null,delay=2000,retry=0
  try{enabled=fs.readFileSync(permit,'utf8')===marker}catch{}
  const read=n=>{
    const file=path.join(folder,n),stat=fs.lstatSync(file)
    if(!stat.isFile()||stat.size<29||stat.size>100*1024)throw Error('invalid')
    const b=fs.readFileSync(file)
    const dec=crypto.createDecipheriv('aes-256-gcm',key,b.subarray(0,12))
    dec.setAAD(Buffer.from(n))
    dec.setAuthTag(b.subarray(12,28))
    const doc=JSON.parse(Buffer.concat([dec.update(b.subarray(28)),dec.final()]).toString('utf8'))
    if(!Number.isSafeInteger(doc.time)||itemName(doc.turn)!==n||!eligible(doc.turn))throw Error('invalid')
    return doc
  }
  function save(turn) {
    const data=serial(turn)
    if(!eligible(turn)||data.length>96*1024)throw Error('invalid')
    const n=itemName(turn),dest=path.join(folder,n)
    if(fs.existsSync(dest)){
      if(!serial(read(n).turn).equals(data))throw Error('conflict')
      return n
    }
    if(list().length>=MAX)throw Error('full')
    const iv=crypto.randomBytes(12)
    const cipher=crypto.createCipheriv('aes-256-gcm',key,iv)
    cipher.setAAD(Buffer.from(n))
    const encrypted=Buffer.concat([cipher.update(serial({time:Date.now(),turn})),cipher.final()])
    const tmp=dest+'.'+crypto.randomBytes(10).toString('hex')+'.tmp'
    const fd=fs.openSync(tmp,'wx',0o600)
    try{
      try{fs.writeFileSync(fd,Buffer.concat([iv,cipher.getAuthTag(),encrypted]));fs.fsyncSync(fd)}finally{fs.closeSync(fd)}
      fs.renameSync(tmp,dest)
    } finally {try{fs.unlinkSync(tmp)}catch{}}
    return n
  }
  const revoke=()=>{
    enabled=false
    try{fs.unlinkSync(permit)}catch{}
    for(const n of list()){
      // Retire unacknowledged entries on an explicit denial. Do not replay them
      // under a later grant, or delete any confirmed archive content.
      try{fs.renameSync(path.join(folder,n),path.join(folder,n+'.disabled'))}catch{}
    }
    mark('disabled')
  }
  function schedule(ms){
    if(stopped||timer)return
    timer=setTimeout(()=>{timer=null;void flush()},ms)
    timer.unref?.()
  }
  async function windowed(){
    const status=await post('capabilities',{})
    if(stopped)return
    if(status?.denied || status?.archive===false || status?.scope==='selected')return revoke()
    if(status?.scope!=='owner'||status.archive!==true)throw Error('offline')
    enabled=true
    if(!fs.existsSync(permit))fs.writeFileSync(permit,marker,{mode:0o600,flag:'wx'})
    const queue=[]
    for(const n of list().slice(0,MAX)){
      try {queue.push({n,...read(n)})}
      catch{try{fs.renameSync(path.join(folder,n),path.join(folder,n+'.invalid'))}catch{};mark('invalid')}
    }
    queue.sort((a,b)=>a.time-b.time||a.n.localeCompare(b.n))
    for (const {n,turn} of queue.slice(0,16)){
      if(stopped)return
      const r=await post('archive-turn',turn)
      if(r?.denied)return revoke()
      if(r?.conflict){fs.renameSync(path.join(folder,n),path.join(folder,n+'.conflict'));mark('conflict');continue}
      if(!['accepted','duplicate'].includes(r?.status))throw Error('unconfirmed')
      fs.unlinkSync(path.join(folder,n))
    }
    delay=2000;retry=0
    mark('ready')
    if(list().length)schedule(250)
  }
  function flush(){
    if(stopped)return Promise.resolve()
    if(current)return current
    if(timer){clearTimeout(timer);timer=null}
    current=windowed().catch(()=>{
      mark('unconfirmed')
      // At most eight background retries per outage. A new turn or restart
      // gets a new delivery opportunity, without entering the model loop.
      if(++retry<=8){schedule(delay);delay=Math.min(delay*2,60000)}
    }).finally(()=>{current=null})
    return current
  }
  return {
    flush,
    async put(turn){
      if(stopped||!eligible(turn))return 'skipped'
      if(!enabled){await flush();if(!enabled||stopped)return 'unconfirmed'}
      try {save(turn);mark('queued');if(!timer)schedule(50);return 'queued'}
      catch{mark('not_queued');return 'unconfirmed'}
    },
    pending:()=>list().length,
    close(){stopped=true;clearTimeout(timer)}
  }
}
