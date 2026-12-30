'use strict'
// Only change the set presented to this agent for a turn. Never register,
// execute or authorize tools here. Unknown tasks keep the host's own set.
const SMART=0,CHAT=1,FULL=2
const groups={
  read:['read','read_image','glob','grep','working_directory'],
  edit:['read','read_image','glob','grep','edit','write','working_directory','pwsh','job_list','job_output','ask_user_question'],
  shell:['pwsh','working_directory','read','glob','grep','job_list','job_output','job_kill','ask_user_question'],
  web:['web_search','web_fetch'],
  schedule:['schedule_create','schedule_list','schedule_view','schedule_edit','ask_user_question'],
  memory:['yihe_search','mcp__yihe__yihe_search','search_conversation_history'],
  notes:['yihe_remember','mcp__yihe__yihe_remember','memory_remember_important'],
  goal:['create_goal','get_goal','update_goal','todo_write'],
  resources:['list_mcp_resources','list_mcp_resource_templates','read_mcp_resource']
}
const narrow=groups=>({groups})
function select(text,mode=SMART,prior=null) {
  if(mode===FULL)return null
  const q=text.trim().toLowerCase()
  if(!q||q.length>2500)return mode===CHAT?narrow([]):null
  const asking=/(?:还?记得|记不记得|以前|之前|上次|那次|聊过|回忆|当时|原话|记忆|说过|说的|私聊|原来|曾经|早先|最初|当初|后来|刚才|更正|改口|原定|谁接手|交给谁|找哪位|约好|约定|存放|放哪|我的偏好|我喜欢什么|我叫什么|你知道我|你(?:以前|曾经|刚才)?(?:跟|对)我说|你告诉我过|我俩聊|我跟你说过|你说过|提到过|我(?:当时|之前)?叫啥|你认识|放在哪|放在了哪|收在哪|what did i|remember when|recall|remind me what)/i.test(q)
  const follow=/^(?:好的?|嗯嗯?|接着|继续|可以|照做|改吧|执行吧|确认|试试|换一个|下一步|然后呢|再来|再试|go ahead|yes|continue|retry|ok)(?:吧|一下|呢|做|执行|试试|看看|下去)?[吧啊哦。.!！?？ ]*$/i.test(q)
  const past=/^(?:那|还有|它|她|他|再|其他|换成|接下来|这个|再来|为啥|为什么|同样|接着|继续|修好|然后|上面|刚才|按你说的|what about|and |again\b)/.test(q)
  if(mode===CHAT)return narrow([])
  if(/^(?:\/|!|@)|(?:完整模式|所有工具|full mode|workflow|工作流|综合任务|子智能体|子代理|多智能体|并行处理|subagent|技能|插件|plugin|agent team|调用工具|调用\s*(?:mcp|api)|发邮件|发消息|发给|发到|生成图片|下载|上传|自动化流程)/i.test(q))return null
  if(follow){
    if(/改吧/.test(q)&&prior?.groups.includes('read'))return narrow(['edit'])
    return prior?.groups?.length?prior:null
  }
  const keys=[]
  if(/(?:上网|联网|网页|搜[一索下搜]|网搜|查资料|查查|网上|天气|气温|实时汇率|股价|新闻|最新|查一下|查下|官网|资料来源|网址|https?:\/\/|web[_ ]?search|\b(?:browse|google|website|weather|look up|search the web|online|news)\b)/i.test(q) &&
      !(asking&&!/(?:上网|联网|网页|天气|新闻|股价|https?:\/\/|官网|网上|网搜|最新消息)/.test(q)))keys.push('web')
  if(/定时|闹钟|每(?:天|周|月|小时|分钟|隔)|提醒我|计划任务|日程|预约提醒|schedule|remind me (?:in|at|to)/i.test(q))keys.push('schedule')
  const local=/(?:文件|文件夹|本机|目录|桌面|仓库|源码|代码|路径|工程|项目|本地|配置|日志|脚本|图片|截图|程序|表格|文档|软件|依赖|[a-z]:[\\/]|\.{1,2}\/|[\w-]+\.(?:py|md|rs|txt|png|jpg|docx|csv|js|json|log|ts)\b|\b(?:file|folder|readme|repo|project|code|source|directory|path|script)\b)/i.test(q)
  const modify=/(?:写入|另存|保存到|保存为|修改|改成|改了|改到|写到|创建|覆盖|写个|写一个|新建|修复|修一下|开发|改一下|更新|编辑|删除|重构|优化|新增|重命名|修正|改掉|\b(?:edit|fix|change|create|write|save|patch|implement|rename|modify|delete|refactor)\b)/i.test(q)
  const shell=/(?:命令|运行|执行|启动|关掉|重启|清理|进程|内存占用|磁盘|显卡|cpu|gpu|调试|压测|跑一下|编译|构建|打包|跑测试|单元测试|测试一下|部署|安装|终端|powershell|pwsh|shell|npm |cargo |git |python |bash |\b(?:run|compile|terminal|execute|build|tests?)\b)/i.test(q)
  // A short report about completed work doesn't request another action.
  if(!keys.length&&!asking&&!shell&&!modify&&q.length<140&&
     /(?:已经|刚才|刚刚|刚把|已在|已核对|刚做完)/.test(q)&&!/(?:帮我|麻烦|请|检查一下|能否|能不能|[?？])/.test(q))return narrow([])
  if(local) keys.push(modify?'edit':'read')
  if(shell)keys.push('shell')
  if(/(?:目标进度|设定目标|创建目标|待办清单|todo|update goal|create goal)/i.test(q))keys.push('goal')
  if(/(?:mcp 资源|mcp资源|mcp resource)/i.test(q))keys.push('resources')
  if(!/(?:记下|记住)(?:了|的|过|来着|没有|吗)/.test(q)&&/(?:请记住|记住|记下|写入记忆|保存记忆|存入忆核|记到|添加笔记|共享笔记|帮我记|remember that|remember this|save.*memory)/i.test(q)&&!/(?:不要|不用|别|不必|无需|do not|don't).{0,8}(?:记|存|remember|save)/i.test(q))keys.push('notes')
  if(asking)keys.push('memory')
  if(keys.length){
    if(past&&prior&&prior.groups.some(x=>['read','edit','shell','web'].includes(x))&&
        !keys.includes('memory')&&!keys.includes('notes'))keys.push(...prior.groups)
    if(new Set(keys.filter(k=>!['read','shell'].includes(k))).size>1 && (local||shell||keys.includes('schedule')))return null
    return narrow([...new Set(keys)])
  }
  if(modify&&prior?.groups.some(k=>['read','edit','shell'].includes(k)))return narrow(['edit'])
  if(past&&prior?.groups?.length&&q.length<=40)return prior
  if(!modify && !shell && !local && /^(?:今天|本次|这次|我的|我家|明天|这周|刚才|这批).{0,30}(?:是|为|叫|确定为|改为)[\p{Script=Han}\d]{1,16}[。！!]?$/u.test(q) && !/请|帮我|给我|提醒|设置|执行/.test(q))return narrow([])
  if(modify||/帮我.{0,12}(?:找|做|看|查|弄|设|搞|创建|生成|整理|处理)|报错|卡住|操作|任务|工具|接入|导出|表单|打开|检测|检查|升级|验证|查询|连接|演示|截图|\b(?:check|find|show|help me|use|send|open|make|generate|verify|investigate)\b/i.test(q))return null
  if(/(?:帮我|能不能帮|麻烦|请你|接着做|按.*(?:执行|做)|更新|导入|备份|核对|处理|生成|搜索|记一下|弄一下|发一下|发个|整理|代码库|数据表|终止|启动|关闭|关掉|重装|运行|拉取|同步|清空|删掉|切换|重试|测试|监控|编写|链接|路径|扫描|解析|连接|播放|发送|上传|统计|改好|改下|保存|查找|检索|提醒|跑一|跑下|查一|查下|给我查)/.test(q)&&
      !/(?:解释|聊聊|分析这句话|翻译|润色|写首|写一首|写段|写一段|文案|起名|讲个|建议)/.test(q))return null
  // Short conversational responses often have neither punctuation nor a verb.
  if(q.length<=32&&/^[\p{Script=Han}\p{P}\p{Z}\p{So}~]+$/u.test(q))return narrow([])
  if(past&&!prior&&q.length<24)return null
  // Simple greetings, general knowledge, discussion and supplied text.
  if(/(?:你好|早安|早上好|下午好|晚上好|晚安|嗨|谢谢|感谢|聊天|聊聊|陪我|我在|我的|今天|昨天|明天|累了|心情|喜欢|难过|开心|怎么样|你[是叫还在会有觉得好想能知道]|是谁|干嘛|在吗|在干|在做|几岁|什么|为什么|怎么|建议|想法|看法|帮我想|请问|帮我写|写一段|写首|写一首|文案|翻译|解释|区别|介绍|总结|润色|推荐|好不好|可爱|说说|唱歌|故事|笑话|[？?]|^(?:hi|hello|hey|why|who|what|how|tell me|explain|translate|thanks)\b)/i.test(q))return narrow([])
  if(/^[\d\s()+*/.×÷=-]+$/.test(q))return narrow([])
  if(q.length<120&&/[了。！!]$/.test(q)&&!/给我|帮我|麻烦|请|替我/.test(q))return narrow([])
  return null
}
const permitted=(choice,registered)=>{
  if(!choice)return null
  const wish=new Set(choice.groups.flatMap(g=>groups[g]||[]))
  // Prefer the authorized memory adapter over a second history reader.
  if(wish.has('mcp__yihe__yihe_search')&&registered.includes('mcp__yihe__yihe_search')){
    wish.delete('search_conversation_history')
    wish.delete('yihe_search')
  }
  if(wish.has('mcp__yihe__yihe_remember')&&registered.includes('mcp__yihe__yihe_remember')){
    wish.delete('memory_remember_important')
    wish.delete('yihe_remember')
  }
  const names=registered.filter(n=>wish.has(n))
  // Missing a needed capability is not a reliable classification.
  if(choice.groups.some(k=>!groups[k].some(n=>names.includes(n)))&&
      !(choice.groups.length===1&&choice.groups[0]==='memory'))return null
  return names
}
function compatible(versions){
  return Array.isArray(versions)&&versions.length===4&&versions.every(x=>typeof x==='string'&&x===versions[0]&&/^0\.2\.\d+(?:[-+][0-9a-z.-]+)?$/i.test(x))
}
function attach(ctx,options,host) {
  const routes=new WeakMap(),pending=new Set()
  let disposed=false,unsupported=!compatible(host),observed=false
  function clear(s){
    if(!s?.undo)return
    const undo=s.undo
    try{undo();pending.delete(s);s.undo=null}catch{unsupported=true;s.compat=2}
  }
  function fallback(s){clear(s);s.compat=2;unsupported=true}
  function forTurn(session,turn) {
    const s=routes.get(session)
    return s?.turn===turn?s:null
  }
  function claimed({agent,message,turn}){
    const session=agent?.session,h=session?.header
    if(disposed||!h||h.origin==='subagent'||h.delegationDepth>0||h.parentSessionId||!Number.isSafeInteger(turn))return
    if(message?.role!=='user'||message?.source?.kind!=='user'||message.source.form)return
    const old=routes.get(session)
    clear(old)
    const s={turn,mode:0,compat:0,visible:0,choice:null,undo:null}
    routes.set(session,s)
    try{
      const mode=s.mode=options(true).toolMode
      const tools=agent.ctx?.tools
      if(unsupported||typeof tools?.restrict!=='function'||typeof tools?.definitions!=='function'||
         typeof tools?.resolve!=='function'||typeof agent.buildRequest!=='function'||!Object.isExtensible(agent))return fallback(s)
      const defs=tools.definitions()
      if(!Array.isArray(defs)||defs.length>4096||defs.some(t=>typeof t?.name!=='string'))return fallback(s)
      const names=defs.map(t=>t.name)
      s.visible=names.length
      // Verify the live request shape before filtering, even on a familiar host.
      if(!observed){s.compat=1;return}
      if(mode===FULL)return
      if(!Array.isArray(message.content)||message.content.some(b=>b?.type!=='text'||typeof b.text!=='string')){
        if(mode===SMART)return
      }
      const text=message.content.map(b=>b.text||'').join('\n')
      const last=old?.mode===mode&&old.turn<turn?old.choice:null
      s.choice=select(text,mode,last)
      // Multiple independent requests in one batch need the combined capability set.
      if(old?.turn===turn&&mode===SMART)s.choice=null
      const keep=permitted(s.choice,names)
      if(keep===null){s.choice=null;return}
      s.undo=tools.restrict({allow:keep})
      if(typeof s.undo!=='function'){s.undo=null;return fallback(s)}
      pending.add(s)
      s.allowed=new Set(keep)
      s.masked=new Set(names.filter(n=>!s.allowed.has(n)))
    }catch{fallback(s)}
  }
  function observe(session,turn,tools,ok){
    const s=forTurn(session,turn)
    if(!s)return 2
    if(!ok||!Array.isArray(tools)||tools.some(x=>typeof x?.name!=='string'))fallback(s)
    else if(s.undo&&tools.some(t=>s.masked?.has(t.name)))fallback(s)
    else if(s.compat===1)s.passed=true
    return s.compat
  }
  function end(session,turn,ok){
    const s=forTurn(session,turn)
    if(!s)return
    clear(s)
    if(s.compat===1&&s.passed&&ok&&!unsupported)observed=true
    s.masked=null;s.allowed=null
  }
  const dispose=()=>{disposed=true;for(const s of [...pending])clear(s)}
  try{
    ctx.on('agent/inbox/claimed',claimed,{prepend:true})
    ctx.on('session/event',(session,event)=>{
      const s=routes.get(session)
      if(s&&event?.type==='turn/start'&&event.data?.turn!==s.turn)clear(s)
      if(s&&event?.type==='turn/end')clear(s)
    })
    ctx.on('session/disposed',session=>{clear(routes.get(session));routes.delete(session)})
    ctx.on('dispose',dispose)
  }catch{unsupported=true;dispose()}
  return {forTurn,observe,end,dispose,fail(session,turn){const s=forTurn(session,turn);if(s)fallback(s)}}
}
module.exports={SMART,CHAT,FULL,attach,compatible,select,permitted}
