// Transient, per-tab state only. No query history in localStorage or on the server.
(() => {
  'use strict';
  const paths = ['/recall', '/conversations', '/knowledge'];
  const root = () => document.getElementById('memory-browser');
  const within = s => root().querySelector(s);
  const scope = () => root().dataset.scope;
  const route = () => root().dataset.route;
  const field = () => within('[name=q]');
  const url = href => new URL(href, location.href);
  const byScope = new Map();
  let carry = '', generation = 0, loading = false;
  const state = key => {
    if (!byScope.has(key)) byScope.set(key, {text:'', views:new Map()});
    return byScope.get(key);
  };
  const local = () => state(scope());
  const query = () => new URLSearchParams(new FormData(within('#mc-search')));
  const views = () => local().views;
  function remember() {
    const params = query(), q = params.get('q').trim();
    const previous = views().get(route());
    const changed = local().text !== q;
    if (changed) {
      const other = views().get('/recall');
      if (other && route()!=='/recall') other.params.set('engine','default');
      for (const view of views().values()) {
        view.params.delete('page');
        view.row = 0;
      }
      carry = '';
    }
    local().text = q;
    const page = new URL(location.href).searchParams.get('page');
    if (page && !changed) params.set('page',page);
    views().set(route(),{params,row:changed ? 0 : previous?.row || 0});
  }
  function target(path,key) {
    const prior = state(key);
    const p = new URLSearchParams(prior.views.get(path)?.params);
    p.set('scope',key);
    p.set('q',prior.text);
    return path+'?'+p;
  }
  function toast(text) {
    const message = within('.mc-meter');
    message.textContent = text;
    message.classList.add('mc-alert');
  }
  function select(item,move) {
    if(!item) return;
    const items = [...root().querySelectorAll('.mc-pick')];
    const row = item.closest('.mc-row');
    const details = row.querySelector('template').content.cloneNode(true);
    within('#mc-detail').replaceChildren(details);
    for(const link of items) {
      link.closest('.mc-row').classList.toggle('mc-chosen',link===item);
      link.setAttribute('aria-current',link===item?'true':'false');
    }
    const view=views().get(route());
    if(view) view.row = items.indexOf(item);
    if (move && matchMedia('(max-width: 1050px)').matches) {
      const pane=within('.mc-inspector');
      pane.focus({preventScroll:true});
      pane.scrollIntoView({block:'start'});
    }
  }
  function markMatches() {
    const q=local().text;
    if (!q) return;
    const literal=q.replace(/[.*+?^$\x7b\x7d()|[\]\\]/g,'\\$&');
    const re = new RegExp(literal,'giu');
    for(const text of root().querySelectorAll('.mc-text, #mc-detail .mc-turn p')) {
      const walk=document.createTreeWalker(text,NodeFilter.SHOW_TEXT);
      const nodes=[];while(walk.nextNode()) nodes.push(walk.currentNode);
      for(const node of nodes) {
        if(node.parentElement.closest('mark')) continue;
        const original=node.data,pieces=document.createDocumentFragment();
        let n=0;
        for (const hit of original.matchAll(re)) {
          const mark=document.createElement('mark');
          mark.textContent=hit[0];pieces.append(original.slice(n,hit.index),mark);n=hit.index+hit[0].length;
        }
        if(n){pieces.append(original.slice(n));node.replaceWith(pieces)}
      }
    }
  }
  function hydrate() {
    const current=local(), data=query();
    const page=url(location.href).searchParams.get('page');
    if(page)data.set('page',page);
    if(current.text!==field().value.trim()){
      const other=views().get('/recall');
      if(other&&route()!=='/recall') other.params.set('engine','default');
      for(const v of current.views.values()){v.params.delete('page');v.row=0}
    }
    current.text=field().value.trim();
    const prev=views().get(route());
    const row=prev?.params.toString()===data.toString()?prev.row:0;
    views().set(route(),{params:data,row});
    within('#mc-carry').hidden=!carry||carry===current.text;
    const items=root().querySelectorAll('.mc-pick');
    select(items[row]||items[0],false);
    markMatches();
    for(const link of document.querySelectorAll('.sidebar a')){
      const path=url(link.href).pathname;
      if(paths.includes(path)) link.href=target(path,scope());
    }
  }
  function setBusy(value) {
    loading=value;
    root().setAttribute('aria-busy',String(value));
    root().inert=value;
    within('#mc-search button[type=submit]').textContent=value?'查询中…':'搜索';
  }
  async function go(href,push=true) {
    const dest=url(href);
    if(dest.origin!==location.origin||!paths.includes(dest.pathname)) return;
    const token=++generation;
    setBusy(true);
    try {
      const resp=await fetch(dest,{cache:'no-store'});
      if(token!==generation)return;
      if(resp.status===400){toast((await resp.text()).slice(0,140));return}
      if(!resp.ok)throw Error();
      const doc=new DOMParser().parseFromString(await resp.text(),'text/html');
      const next=doc.getElementById('memory-browser');
      if(token!==generation)return;
      if(!next||!doc.querySelector('.sidebar')||next.dataset.route!==dest.pathname)throw Error();
      if(push)history.pushState(null,'',dest);
      document.title=doc.title;
      document.querySelector('.sidebar').replaceWith(doc.querySelector('.sidebar'));
      root().replaceWith(next);
      hydrate();
      window.scrollTo(0,0);
    } catch {
      if(token===generation) {
        if(!push)location.reload();
        else toast('查询未完成，原结果暂时保留。请刷新页面检查登录状态。');
      }
    } finally {if(token===generation)setBusy(false)}
  }
  function runSearch() {
    carry='';
    const p=query();p.delete('page');
    views().delete(route());
    go(route()+'?'+p);
  }
  async function options() {
    if(loading)return;
    remember();
    const dlg=within('#mc-dialog'), box=within('#mc-preferences'), error=within('#mc-pref-error');
    box.textContent='正在读取全局设置…';error.textContent='';dlg.showModal();
    try {
      const resp=await fetch('/retrieval?scope='+encodeURIComponent(scope()),{cache:'no-store'});
      const doc=new DOMParser().parseFromString(await resp.text(),'text/html');
      const form=doc.querySelector('form.ix-form'), status=doc.querySelector('[role=status]');
      if(!resp.ok||!form||!status)throw Error();
      if(!dlg.open)return;
      box.replaceChildren(form,status);
    } catch {box.textContent='未能读取设置，请检查登录状态或打开完整索引页。'}
  }
  async function apply(form) {
    const dlg=within('#mc-dialog'),error=within('#mc-pref-error');
    if(form.dataset.saving)return;
    const p=new URLSearchParams(new FormData(form));
    p.set('action','apply');
    form.dataset.saving='1';form.inert=true;
    error.textContent='正在保存…';
    dlg.querySelectorAll('button[data-close]').forEach(b=>b.disabled=true);
    try {
      const resp=await fetch('/retrieval?inline=1&scope='+encodeURIComponent(scope()),{method:'POST',body:p});
      if(!resp.ok){
        error.textContent=(await resp.text()).slice(0,150);return;
      }
      if(!(await resp.json()).ok)throw Error();
      dlg.close();
      const recall=views().get('/recall');
      if(recall)recall.params.set('engine','default');
      if(route()==='/recall')within('[name=engine][value=default]').checked=true;
      remember();
      await go(target(route(),scope()),false);
      if(!within('.mc-meter').classList.contains('mc-alert')){
        history.replaceState(null,'',target(route(),scope()));
        const tag=document.createElement('strong');tag.textContent='设置已应用 · ';
        within('.mc-meter').prepend(tag);
      }
    } catch {error.textContent='保存结果未知，请先刷新设置确认，未自动重试。'}
    finally {
      delete form.dataset.saving;form.inert=false;
      dlg.querySelectorAll('button[data-close]').forEach(b=>b.disabled=false);
    }
  }
  document.addEventListener('cancel',e=>{if(within('.ix-form[data-saving]'))e.preventDefault()},true);
  document.addEventListener('submit',e=>{
    if(e.target.id==='mc-search'){e.preventDefault();if(!loading)runSearch()}
    if(e.target.matches('#mc-dialog .ix-form')){e.preventDefault();apply(e.target)}
  });
  document.addEventListener('input',e=>{
    if(e.target===field()&&route()==='/recall'&&field().value.trim()!==local().text)
      within('[name=engine][value=default]').checked=true;
  });
  document.addEventListener('change',e=>{
    if(e.target.matches('#mc-search select,#mc-search input[type=radio]')&&!loading){
      if(e.target.type==='radio'&&!field().value.trim())return;
      runSearch();
    }
  });
  document.addEventListener('click',e=>{
    if(e.defaultPrevented||e.button||e.ctrlKey||e.shiftKey||e.metaKey||e.altKey)return;
    const el=e.target.closest('a,button');if(!el)return;
    const path=el.href && url(el.href).pathname;
    if(el.matches('[data-close]')){within('#mc-dialog').close();return}
    if(el.id==='mc-back'){const row=within('.mc-chosen a');if(row){row.focus();row.scrollIntoView({block:'center'})}else field().focus();return}
    if(el.id==='mc-carry'){
      field().value=carry;
      if(route()==='/recall')within('[name=engine][value=default]').checked=true;
      runSearch();return
    }
    if(el.matches('.mc-pick')){e.preventDefault();select(el,true);markMatches();return}
    if(el.matches('.mc-index') || el.matches('.sidebar a')&&path==='/retrieval'){
      e.preventDefault();options();return;
    }
    if(el.matches('[data-area],[data-tab],[data-move]')||el.matches('.sidebar a')&&paths.includes(path)){
      e.preventDefault();if(loading)return;
      const prev=scope();
      remember();
      if(el.hasAttribute('data-area')){
        const next=el.dataset.area;
        if(next!==prev){carry=local().text;go(target(route(),next))}
      }else if(el.hasAttribute('data-move')){
        carry='';go(el.href)
      }else go(target(path,prev));
    }
  });
  document.addEventListener('keydown',e=>{
    if(e.key==='/'&&!e.ctrlKey&&!e.altKey&&!e.metaKey&&!e.isComposing&&!loading&&!within('dialog').open&&!e.target.matches('input,textarea,select,[contenteditable]')){
      e.preventDefault();field().focus();field().select();
    }
  });
  window.addEventListener('popstate',()=>{carry='';go(location.href,false)});
  hydrate();
})();
