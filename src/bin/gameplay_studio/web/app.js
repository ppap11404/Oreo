import * as M from './model.js'
import * as V from './views.js'

const $=q=>document.querySelector(q)
const el=id=>document.getElementById(id)
const s={base:null,plugins:[],index:0,tab:'tree',tree:null,track:null,section:'mode',role:'data',sel:null,
  wire:null,frame:0,playing:false,loop:true,view:null,collapsed:false,show:false,snap:true,
  undo:[],redo:[],busy:false,ended:false,dirty:false}
const active=()=>s.plugins[s.index]
const model=()=>M.getData(active())
const tree=m=>M.item(m.data.behaviors,s.tree)
const track=m=>M.item(m.data.timelines,s.track)
const metadata=m=>M.item(m.editor.trees,s.tree)
const layout=(m,positions)=>{
  if(!m.editor.trees||typeof m.editor.trees!=='object'||Array.isArray(m.editor.trees))m.editor.trees={}
  m.editor.trees[s.tree]=positions
}
const dataRole=()=>s.tab==='ui'?'layout':'data'
const session=location.hash.slice(1)||sessionStorage.getItem('studio')
if(session){sessionStorage.setItem('studio',session);history.replaceState(null,'',location.pathname)}
let timer,drag,anim,sourceTime=0,lastScroll='',closeDialog
const info=(text,bad=false)=>{
  const n=el('notice')
  n.className=bad?'visible bad':'visible';n.textContent=text
  clearTimeout(timer);timer=setTimeout(()=>n.className='',bad?7000:3200)
}
function dialog(title,text,confirm='',value=null){
  return new Promise(resolve=>{
    const d=el('dialog')
    if(d.open){resolve(null);return}
    d.innerHTML=`<div><strong>${V.esc(title)}</strong>${V.btn('close','close','','关闭')}</div>
      <pre>${V.esc(text)}</pre>${value==null?'':'<input id="nameInput" maxlength="48" aria-label="新名称" autocomplete="off">'}
      <div>${confirm?V.btn('close','','取消','','','plain'):''}${V.btn('confirm','',confirm||'知道了','','','primary')}</div>`
    closeDialog=ok=>{
      const answer=ok?(value==null?true:el('nameInput').value.trim()):null
      d.close();closeDialog=null;resolve(answer)
    }
    d.showModal()
    if(value!=null){el('nameInput').value=value;el('nameInput').select()}
    else $('[data-a="confirm"]').focus()
  })
}
el('dialog').addEventListener('cancel',e=>{e.preventDefault();closeDialog?.(false)})
async function api(route,body={}){
  const r=await fetch('/api/'+route,{method:'POST',headers:{'Content-Type':'application/json','X-Oreo-Key':session||''},body:JSON.stringify(body)})
  const payload=await r.json()
  if(!r.ok)throw Error(payload.error||'调用失败')
  return payload
}
function savePoint(){
  return {index:s.index,tab:s.tab,tree:s.tree,track:s.track,section:s.section,role:s.role,frame:s.frame,sel:s.sel,
    sources:{...active().sources}}
}
function remember(before,group=false){
  if(!Object.keys(active().sources).some(k=>before.sources[k]!==active().sources[k]))return false
  if(!group)s.undo.push(before)
  if(s.undo.length>70)s.undo.shift()
  s.redo.length=0
  if(!group)sourceTime=0
  return true
}
function travel(back){
  const from=back?s.undo:s.redo, to=back?s.redo:s.undo
  const prev=from.pop()
  if(!prev)return
  const {sources,...nav}=prev
  to.push({...nav,sources:{...s.plugins[nav.index].sources}})
  stop()
  sourceTime=0;Object.assign(s,nav,{view:null,wire:null})
  active().sources=sources
  draw()
}
function change(fn,roles=[dataRole()]){
  const p=active(),before=savePoint()
  try{
    const m=model()
    fn(m)
    M.patchSource(p,Object.fromEntries(roles.map(k=>[k,m[k]])))
    remember(before)
  }catch(e){
    const {sources,...nav}=before
    p.sources=sources;Object.assign(s,nav)
    throw e
  }
}
function dirty(){
  if(!s.base)return
  const n=M.changes(s.base,s.plugins).edits.length
  s.dirty=n>0
  el('saved').textContent=n?`${n} 处文件更改`:'已保存'
  el('saved').className=n?'unsaved':''
  $('[data-a="undo"]').disabled=!s.undo.length
  $('[data-a="redo"]').disabled=!s.redo.length
  document.title=(n?'● ':'')+s.base.name+' · OREO 玩法工坊'
}
function load(project){
  s.base=project
  s.plugins=project.plugins.map(p=>({...p,sources:{...p.sources}}))
  s.index=Math.max(0,s.plugins.findIndex(p=>p.sources.data?.includes('"behaviors"')))
  s.undo=[];s.redo=[];s.tab='tree';s.section='mode';s.role='data'
  reset()
}
function reset(){
  stop()
  s.sel=null;s.frame=0;s.wire=null;s.view=null;s.tree=null;s.track=null
  sourceTime=0
}
function prepare(s,m){
  if(s.tab==='tree'){
    if(!M.own(m.data.behaviors,s.tree))s.tree=Object.keys(m.data.behaviors||{})[0]||''
    if(s.sel===null)s.sel=tree(m)?.root||''
  }else if(s.tab==='timeline'){
    if(!M.own(m.data.timelines,s.track))s.track=Object.keys(m.data.timelines||{})[0]||''
    if(s.sel===null)s.sel=0
    if(track(m))s.frame=M.clamp(s.frame,0,track(m).duration)
  }else if(s.tab==='ui'&&s.sel===null)s.sel=m.layout.length?0:-1
}
function paintGraph(m=model(),pos){
  const g=el('graph')
  if(!g)return
  const t=tree(m)
  pos??=M.places(t,metadata(m))
  if(!s.view)s.view=M.fit(g.getBoundingClientRect(),pos)
  el('world').innerHTML=V.drawGraph(s,t,pos)
  moveGraph()
}
function moveGraph(){
  const {x,y,z}=s.view
  el('world').style.transform=`translate(${x}px,${y}px) scale(${z})`
  el('zoom').textContent=Math.round(z*100)+'%'
  el('graph').style.backgroundPosition=`${x}px ${y}px`
}
function zoom(factor,cx,cy){
  const g=el('graph').getBoundingClientRect(),v=s.view
  const x=cx==null?g.width/2:cx-g.left,y=cy==null?g.height/2:cy-g.top
  const z=M.clamp(v.z*factor,.08,2.2)
  v.x=x-(x-v.x)*z/v.z;v.y=y-(y-v.y)*z/v.z;v.z=z
  moveGraph()
}
function fitHud(){
  if(!el('hud'))return
  const area=$('.artboard').getBoundingClientRect()
  const z=Math.max(.05,Math.min((area.width-30)/1096,(area.height-65)/720))
  el('hud').style.transform='scale('+z+')'
  el('hudBox').style.cssText=`width:${1096*z}px;height:${720*z}px`
}
function lines(){
  const src=el('source')
  if(!src)return
  const count=src.value.split('\n').length
  el('lines').textContent=Array.from({length:Math.min(count,20000)},(_,i)=>i+1).join('\n')
  el('lines').scrollTop=src.scrollTop
}
function draw(){
  const p=active()
  if(!p||s.ended)return
  const id=[s.index,s.tab,s.section,s.role].join('/')
  const left=lastScroll===id?el('palette').scrollTop:0
  const right=lastScroll===id?el('props').scrollTop:0
  const center=lastScroll===id?$('.scroll')?.scrollTop:0
  lastScroll=id
  el('work').classList.toggle('collapsed',s.collapsed)
  el('work').dataset.tab=s.tab
  el('top').innerHTML=V.head(s,p)
  el('nav').innerHTML=V.nav(s)
  dirty()
  let out,m
  try{
    if(s.tab==='code'){
      if(!V.roles(p).includes(s.role))s.role=V.roles(p)[0]
      out=V.code(s,p)
    }else if(!M.own(p.sources,dataRole())){
      out=['',V.toolbar(s,'插件')+V.empty('没有声明此入口',`在 plugin.toml 的 [runtime] 中声明 ${dataRole()} 后重新打开。`),'','未配置']
    }else{
      m=model();prepare(s,m)
      out=V[s.tab](s,m)
    }
  }catch(e){out=['',V.toolbar(s,'数据检查')+V.empty('此页暂时无法绘制',e.message),'','请检查源码']}
  el('palette').innerHTML=out[0];el('palette').scrollTop=left
  el('editor').innerHTML=out[1]
  el('props').innerHTML=out[2];el('props').scrollTop=right
  el('status').innerHTML=V.status(s,p,out[3])
  if($('.scroll'))$('.scroll').scrollTop=center||0
  if(el('source')){
    el('source').value=out[4];lines()
    el('source').onscroll=()=>el('lines').scrollTop=el('source').scrollTop
  }
  if(el('graph'))paintGraph(m)
  if(el('hud'))fitHud()
}
function chooseMap(ids){
  return new Promise(resolve=>{
    const d=el('dialog')
    d.innerHTML='<div><strong>选择试玩地图</strong>'+V.btn('close','close','','关闭')+'</div>'+
      '<p>单机 · 1 名电脑对手 · 选择可信地图后直接进入对局</p>'+
      '<input type="search" id="mapSearch" placeholder="搜索地图或文件夹" aria-label="搜索地图" autocomplete="off">'+
      '<section id="mapList" aria-label="试玩地图"></section><div><small id="mapCount"></small>'+V.btn('close','','取消','','','plain')+'</div>'
    const list=el('mapList'), search=el('mapSearch')
    const source={project:'项目',game:'游戏',sample:'内置'}
    const render=()=>{
      const query=search.value.trim().toLowerCase()
      const visible=ids.filter(id=>id.toLowerCase().includes(query))
      const rows=visible.map(id=>{
        const button=document.createElement('button'), tag=document.createElement('span')
        button.type='button'
        button.dataset.map=id
        tag.textContent=source[id.split('/')[0]]
        button.append(tag,document.createTextNode(id.slice(id.indexOf('/')+1)))
        button.onclick=()=>closeDialog?.(id)
        return button
      })
      list.replaceChildren(...rows)
      if(!rows.length)list.textContent='没有匹配的地图，请换个关键词。'
      el('mapCount').textContent='共 '+rows.length+' 张地图'
    }
    closeDialog=answer=>{
      if(answer===true)answer=list.querySelector('button:focus')?.dataset.map||list.querySelector('button')?.dataset.map
      if(answer===undefined)return
      d.close();d.replaceChildren();closeDialog=null;resolve(answer||null)
    }
    search.oninput=render;render();d.showModal();search.focus()
  })
}
let previewTimer
function watchPreview(){
  clearTimeout(previewTimer)
  previewTimer=setTimeout(async()=>{
    if(s.ended)return
    try{
      const status=await api('status')
      if(status.running)watchPreview()
      else if(status.ok){
        const outcome={won:'胜利',lost:'战败',draw:'平局'}[status.report.result]||'试玩结束'
        info(outcome+' · 已运行 '+status.report.frames+' 帧')
      }
      else info(status.script_errors?.[0]||status.report.reason||'对局或玩法加载未完成，请检查插件、游戏配置和地图。',true)
    }catch(e){info(e.message,true)}
  },1500)
}
async function operation(which){
  if(s.busy)return
  stop()
  s.busy=true;el('app').inert=true;document.body.classList.add('busy')
  try{
    if(which==='refresh'){
      if(s.dirty&&!await dialog('重新读取','将放弃所有未保存的修改。','读取'))return
      load(await api('open'));draw();info('已读取本地项目');return
    }
    if(which==='exit'){
      if(!await dialog('退出玩法工坊',s.dirty?'还有未保存的修改。退出后将丢失这些修改。':'本地服务将停止。','退出'))return
      await api('close');s.ended=true;s.dirty=false;sessionStorage.removeItem('studio')
      el('app').innerHTML='<div class="empty">已退出。可以关闭此页。</div>';return
    }
    const map=which==='play'?await chooseMap((await api('maps')).maps):null
    if(which==='play'&&!map)return
    const draft=M.changes(s.base,s.plugins)
    if(which==='check'){
      const result=await api('check',draft)
      await dialog('校验通过',result.report);return
    }
    if(draft.edits.length||which==='save'){
      const result=await api('save',draft)
      s.base=result.project;sourceTime=0
      s.plugins=result.project.plugins.map(p=>({...p,sources:{...p.sources}}))
      dirty()
      if(result.warning){await dialog('试玩同步',result.warning);return}
      if(which==='save'){info(result.backup?'已保存，旧文件已备份到 StudioOutput':'已校验，当前没有改动');return}
    }
    const result=await api(which,map?{revision:s.base.revision,map}:{revision:s.base.revision,edits:[]})
    if(which==='export')await dialog('已导出玩法包',result.archive+'\n\n将 ZIP 解压到 Mods 下的独立目录即可载入。')
    else {info('正在进入对局 · '+result.map);watchPreview()}
  }catch(e){
    await dialog('操作未完成',e.message+'\n\n请修正内容并重试。编辑区中的修改仍然保留。')
  }finally{s.busy=false;el('app').inert=false;document.body.classList.remove('busy')}
}
function stop(){
  if(anim)cancelAnimationFrame(anim)
  anim=0;s.playing=false
}
function seek(f,t=track(model())){
  if(!el('scene'))return
  s.frame=M.clamp(Math.round(f),0,t.duration)
  el('needle').style.left=(s.frame/t.duration*100)+'%'
  el('scene').innerHTML=V.scene(t,s.frame)
  el('frame').value=s.frame
}
function playback(){
  if(s.playing){stop();draw();return}
  const t=track(model())
  if(!t)return
  s.playing=true
  if(s.frame>=t.duration)s.frame=0
  const origin=performance.now()-s.frame*1000/15
  draw()
  const run=now=>{
    if(!s.playing||!el('scene'))return
    let f=Math.max(0,Math.floor((now-origin)*15/1000))
    if(f>t.duration&&!s.loop){stop();s.frame=t.duration;draw();return}
    f%=t.duration+1
    if(f!==s.frame)seek(f,t)
    anim=requestAnimationFrame(run)
  }
  anim=requestAnimationFrame(run)
}

function addNode(kind,at){
  change(m=>{
    const t=tree(m)
    if(!t)throw Error('请先新建行为树')
    const n=M.makeNode(t,kind,m.data.timelines)
    let par=M.node(t,s.wire||s.sel)
    if(!M.group(par))par=M.parent(t,par?.id)
    if(M.group(par)&&par.children.length<(['not','cooldown'].includes(par.kind)?1:24))M.link(t,par.id,n.id)
    const pos=M.places(t,metadata(m))
    if(at){
      pos[n.id]=[Math.round(at[0]-M.box.w/2),Math.round(at[1]-M.box.h/2)]
      layout(m,pos)
    }else{
      layout(m,M.arrange(t));s.view=null
    }
    s.sel=n.id;s.wire=null
  },['data','editor'])
}
function addWidget(kind,at){
  change(m=>{
    if(!M.own(M.widgets,kind)||m.layout.length>=128)throw Error('控件类型无效或数量已达上限')
    const w={id:M.unique(kind,m.layout.map(w=>w.id)),kind,color:'#6ce4c4',x:0,y:0,...M.clone(M.widgets[kind][2])}
    const [x,y]=at||[548,360]
    M.setRect(w,x-w.w/2,y-w.h/2)
    s.sel=m.layout.length;m.layout.push(w)
  })
}
function addKey(kind,at){
  change(m=>{
    const t=track(m)
    if(!t)throw Error('请先新建时间轴')
    const k=M.newKey(t,kind,at??s.frame)
    s.frame=k.at;s.sel=t.keys.indexOf(k)
  })
}
async function documentAction(action){
  const isTree=s.tab==='tree',group=isTree?'behaviors':'timelines',key=isTree?'tree':'track'
  const defs=model().data[group]||{},id=s[key],name=isTree?'行为树':'时间轴'
  if(action==='delDoc'){
    if(!await dialog('删除'+name,`删除 ${id} 后，请同时检查脚本中的引用。`,'删除'))return
    change(m=>{
      delete m.data[group][id]
      if(isTree&&m.editor.trees)delete m.editor.trees[id]
      s[key]='';s.sel=null;s.frame=0;s.view=null
    },isTree?['data','editor']:['data'])
    return
  }
  const value=await dialog((action==='cloneDoc'?'复制':'新建')+name,'使用英文字母开头，允许字母、数字、点、短横线和下划线。','确定',M.unique(action==='cloneDoc'?id+'Copy':isTree?'patrol':'pulse',Object.keys(defs)))
  if(!value)return
  if(!M.validId(value)||M.own(defs,value))throw Error('名称无效或已被使用')
  change(m=>{
    const docs=m.data[group]??={}
    docs[value]=action==='cloneDoc'?M.clone(docs[id]):isTree?
      {root:'root',interval:15,nodes:[{id:'root',kind:'selector',children:['idle']},{id:'idle',kind:'guard'}]}:
      {duration:45,keys:[{at:0,kind:'light',size:'small',anchor:'cell'}]}
    s[key]=value;s.sel=null;s.frame=0;s.view=null
  })
}
function insert(mode){
  if(s.tab==='tree'){
    change(m=>{
      const t=tree(m),n=M.node(t,s.sel)
      if(!n)return
      if(n.id===t.root)throw Error('删除前请先选择其他根节点')
      M.detach(t,n.id);t.nodes.splice(t.nodes.indexOf(n),1)
      const pos=metadata(m);if(pos)delete pos[n.id]
      s.sel=null
    },['data','editor'])
  }else if(s.tab==='ui'||s.tab==='timeline'){
    change(m=>{
      const isUI=s.tab==='ui',list=isUI?m.layout:track(m).keys
      const a=list[s.sel];if(!a)return
      if(mode==='duplicate'){
        if(list.length>=(isUI?128:256))throw Error('数量已达上限')
        const o=M.clone(a)
        if(isUI){
          o.id=M.unique(o.id.slice(0,38)+'Copy',list.map(w=>w.id))
          const [x,y]=M.rect(o);M.setRect(o,x+16,y+16)
        }else{
          o.at=Math.min(o.at+3,track(m).duration-(o.frames||0));s.frame=o.at
        }
        list.splice(++s.sel,0,o)
      }else{
        list.splice(s.sel,1);s.sel=Math.min(s.sel,list.length-1)
      }
    })
  }
}
async function action(a,v){
  if(closeDialog){if(a==='confirm'||a==='close')closeDialog(a==='confirm');return}
  if(s.busy||!s.base)return
  if(['save','check','export','play','refresh','exit'].includes(a))return operation(a)
  if(a==='animate')return playback()
  if(a!=='loop')stop()
  s.wire=a==='link'||a==='select'||a==='addNode'?s.wire:null
  switch(a){
    case 'help':return dialog('操作提示',[
      '行为树  ·  从左侧添加节点，拖动父节点下方端口连接子节点。点击连线序号可以断开。空白处平移，滚轮缩放，F 键适应画布。',
      '时间轴  ·  拖动播放头或菱形关键帧，空格预览。相同帧按数据顺序执行。动画素材和伤害请在游戏内核对。',
      '界面  ·  拖动控件定位，右下角缩放，方向键微调。Ctrl+D 复制，Delete 删除。世界标签以示意单位为中心。',
      '保存  ·  Ctrl+S 保存全部插件，Ctrl+Enter 仅校验，Ctrl+Z 撤销，Ctrl+Y 重做。导出和试玩将先保存。备份与 ZIP 位于 StudioOutput。',
      '对局  ·  单机按 F12 查看调试面板，F6 重载界面，F5 检查规则变更。改变本局既有事件的逻辑需要重新开局。'
    ].join('\n\n'))
    case 'undo':case 'redo':return travel(a==='undo')
    case 'tab':s.tab=v;reset();break
    case 'code':s.role=dataRole();s.tab='code';reset();break
    case 'role':s.role=v;sourceTime=0;break
    case 'collapse':s.collapsed=!s.collapsed;s.view=null;break
    case 'format':
      if(['data','layout'].includes(s.role)){
        const before=savePoint(),p=active()
        p.sources[s.role]=M.stringify(M.parseForEditing(p.sources[s.role]))
        remember(before)
      }break
    case 'addDoc':case 'cloneDoc':case 'delDoc':await documentAction(a);break
    case 'fit':s.view=null;break
    case 'plus':case 'minus':zoom(a==='plus'?1.16:1/1.16);return
    case 'arrange':change(m=>{layout(m,M.arrange(tree(m)));s.view=null},['editor']);break
    case 'selectRoot':s.sel='';break
    case 'select':
      if(s.wire)change(m=>{M.link(tree(m),s.wire,v)})
      s.wire=null;s.sel=v;break
    case 'link':s.wire=s.wire===v?null:v;break
    case 'detach':change(m=>M.detach(tree(m),v));break
    case 'childUp':case 'childDown':change(m=>{
      const row=M.node(tree(m),s.sel).children,i=Number(v),j=i+(a==='childUp'?-1:1)
      if(j>=0&&j<row.length)[row[i],row[j]]=[row[j],row[i]]
    });break
    case 'root':change(m=>{const t=tree(m);M.detach(t,s.sel);t.root=s.sel});break
    case 'addNode':addNode(v);break
    case 'del':case 'duplicate':insert(a);break
    case 'addKey':addKey(v);break
    case 'key':s.sel=Number(v);s.frame=track(model()).keys[s.sel].at;break
    case 'stop':s.frame=0;break
    case 'loop':s.loop=!s.loop;break
    case 'widget':s.sel=Number(v);break
    case 'addWidget':addWidget(v);break
    case 'hide':change(m=>{const w=m.layout[Number(v)];w.hidden=!w.hidden});break
    case 'previewHUD':return previewHUD()
    case 'hideAll':s.show=!s.show;break
    case 'snap':s.snap=!s.snap;break
    case 'raise':case 'lower':
      change(m=>{
        const i=s.sel,j=i+(a==='raise'?1:-1)
        if(j>=0&&j<m.layout.length){[m.layout[i],m.layout[j]]=[m.layout[j],m.layout[i]];s.sel=j}
      });break
    case 'section':s.section=v;break
    case 'newMode':change(m=>{m.data.mode={id:'defense',victory:'engine'}});break
    case 'dropMode':
      if(await dialog('移除模式','该插件的脚本将失去 Mode 接口。','确定'))change(m=>{delete m.data.mode})
      break
    case 'newDef':{
      const r=s.section==='resources'
      const id=await dialog(r?'创建资源':'创建属性','用英文标识在 Lua 中引用这项数据。','创建',M.unique(r?'energy':'shield',Object.keys(model().data[s.section]||{})))
      if(!id)return
      change(m=>{
        const defs=m.data[s.section]??={}
        if(!M.validId(id)||M.own(defs,id))throw Error('此标识已经存在或不符合格式')
        defs[id]=r?{initial:50,max:100,income:1,period:15}:{scope:'unit',initial:50,min:0,max:100,regen:1,period:15}
      });break
    }
    case 'dropDef':
      if(await dialog('删除定义','请检查脚本和界面中对 '+v+' 的引用。','删除'))change(m=>{delete m.data[s.section][v]})
      break
    default:return
  }
  draw()
}

function edit(control){
  const k=control.dataset.f
  if(!k||k==='_')return
  stop()
  if(!control.checkValidity()){control.reportValidity();return}
  let v=control.type==='number'?control.valueAsNumber:control.type==='checkbox'?control.checked:control.value
  if(typeof v==='number'&&!Number.isSafeInteger(v))throw Error('请输入整数')
  change(m=>{
    if(s.tab==='tree'){
      const t=tree(m),n=M.node(t,s.sel)
      if(k==='root'){M.detach(t,v);t.root=v}
      else if(!n)t[k]=v
      else if(k==='id'){M.rename(t,n,v,metadata(m));s.sel=v}
      else n[k]=v
    }else if(s.tab==='timeline'){
      const t=track(m)
      if(k==='duration'){
        if(t.keys.some(a=>a.at+(a.frames||0)>v))throw Error('仍有关键帧超出这个时长，请先移动或缩短关键帧')
        t.duration=v;s.frame=Math.min(v,s.frame)
      }else{
        t.keys[s.sel][k]=v
        if(k==='at')s.frame=v
      }
    }else if(s.tab==='ui'){
      const w=m.layout[s.sel]
      if(k==='id'&&(!M.validId(v)||m.layout.some(o=>o!==w&&o.id===v)))throw Error('请使用唯一的控件标识')
      if(k==='anchor'){
        const [x,y]=M.rect(w)
        w.anchor=v;M.setRect(w,x,y)
      }else if(k==='items')w.items=v?v.split('\n'):[]
      else if(v==='')delete w[k]
      else w[k]=v
    }else if(s.tab==='mode'){
      if(k.startsWith('def/')){
        const [,idx,f]=k.split('/'),defs=m.data[s.section],id=Object.keys(defs)[Number(idx)]
        if(f==='key'&&id!==v){
          if(!M.validId(v)||M.own(defs,v))throw Error('请使用唯一的英文标识')
          m.data[s.section]=Object.fromEntries(Object.entries(defs).map(([k,d])=>[k===id?v:k,d]))
        }else if(f!=='key')defs[id][f]=v
      }else{
        const c=m.data.mode
        if(k==='id'&&!M.validId(v))throw Error('请输入英文模式标识')
        if(k==='sharedVision'){
          if(v==='auto')delete c[k]
          else c[k]=v==='true'
        }else c[k]=v
        if(k==='victory'){
          if(v==='score')c.scoreLimit??=20
          if(v==='survive')c.duration??=9000
        }
      }
    }
  },s.tab==='tree'?['data','editor']:[dataRole()])
  dirty()
}
function pick(k,v){
  stop()
  if(k==='plugin'){
    s.index=Number(v);reset()
    if(!M.own(active().sources,dataRole())&&s.tab!=='code')s.tab='code'
  }else if(k==='document'){
    s.sel=null;s.wire=null;s.frame=0;s.view=null
    if(s.tab==='tree')s.tree=v
    else s.track=v
  }
  draw()
}
const attempt=fn=>{try{return fn()}catch(e){info(e.message,true);draw()}}
function codeEdit(e){
  const src=el('source')
  if(src.readOnly)return
  const prev=savePoint(),now=performance.now()
  active().sources[s.role]=src.value
  const before=s.undo.at(-1)
  const merge=before&&before.tab==='code'&&before.role===s.role&&before.index===s.index&&now-sourceTime<700
  remember(prev,merge)
  sourceTime=now;dirty();lines()
}
let changingTo
document.addEventListener('pointerdown',e=>{changingTo=e.target},true)
document.addEventListener('pointerup',()=>{changingTo=null},true)
document.addEventListener('change',e=>attempt(()=>{
  const c=e.target
  if(c.id==='source')return
  if(c.id==='frame'){stop();seek(Number(c.value)||0);draw();return}
  if(c.dataset.pick){pick(c.dataset.pick,c.value);return}
  if(!c.dataset.f)return
  edit(c)
  // Keep the following click, tab or drag alive when a previous input blurs.
  if(changingTo&&changingTo!==c&&changingTo.closest('button,[data-node],[data-widget],[data-key],input,select,textarea')){
    if(el('hud'))refreshHud(model())
    return
  }
  if(document.activeElement?.dataset?.f&&document.activeElement!==c){
    if(el('hud'))refreshHud(model())
    return
  }
  draw()
}))
document.addEventListener('input',e=>{if(e.target.id==='source')codeEdit(e)})
document.addEventListener('click',e=>{
  const b=e.target.closest('[data-a]')
  if(b&&!b.disabled)action(b.dataset.a,b.dataset.v).catch(err=>{info(err.message,true);draw()})
})
function refreshHud(m){
  const area=el('hud')
  if(!area)return
  area.querySelectorAll('[data-widget]').forEach(x=>x.remove())
  area.insertAdjacentHTML('beforeend',V.editWidgets(m.layout,s))
}
function atGraph(e){
  const r=el('graph').getBoundingClientRect(),v=s.view
  return [(e.clientX-r.left-v.x)/v.z,(e.clientY-r.top-v.y)/v.z]
}
function atWidget(e){
  const r=el('hud').getBoundingClientRect()
  return [(e.clientX-r.left)*1096/r.width,(e.clientY-r.top)*720/r.height]
}
function atFrame(e,t){
  const r=el('ruler').getBoundingClientRect()
  return M.clamp(Math.round((e.clientX-r.left)/r.width*t.duration),0,t.duration)
}
function begin(e){
  if(s.busy||s.ended||!s.base||closeDialog||!e.target.closest('#editor')||!e.isPrimary||e.button>1)return
  const target=e.target
  if(target.closest('input,select,textarea,[data-a]'))return
  const card=target.closest('[data-node]'),widget=target.closest('[data-widget]'),key=target.closest('[data-key]')
  const base={x:e.clientX,y:e.clientY,id:e.pointerId}
  if(target.closest('#graph')){
    const m=model(),t=tree(m),pos=M.places(t,metadata(m))
    if(!card||e.button===1){
      drag={...base,type:'pan',pan:{...s.view}}
    }else{
      const id=card.dataset.node
      if(s.wire&&s.wire!==id){action('select',id).catch(err=>info(err.message,true));return}
      s.sel=id
      const link=target.classList.contains('out')
      drag={...base,type:link?'link':'node',node:id,m,pos,at:atGraph(e),start:pos[id].slice()}
      s.wire=link?id:null
      paintGraph(m,pos)
    }
  }else if(widget){
    const m=model(),i=Number(widget.dataset.widget)
    drag={...base,type:target.classList.contains('resize')?'resize':'widget',m,i,at:atWidget(e),start:M.rect(m.layout[i])}
    s.sel=i;refreshHud(m)
  }else if(target.closest('.sequencer')){
    stop()
    const m=model(),t=track(m)
    if(key)s.sel=Number(key.dataset.key)
    drag={...base,m,type:key?'key':'scrub'}
    seek(key?t.keys[s.sel].at:atFrame(e,t),t)
  }else return
  e.preventDefault()
  el('editor').setPointerCapture(e.pointerId)
}
function move(e){
  const d=drag
  if(!d||d.id!==e.pointerId)return
  const dx=e.clientX-d.x,dy=e.clientY-d.y
  if(Math.abs(dx)+Math.abs(dy)<3&&!d.moved)return
  d.moved=true
  if(d.type==='pan'){
    s.view={...d.pan,x:d.pan.x+dx,y:d.pan.y+dy};moveGraph()
  }else if(d.type==='node'){
    const at=atGraph(e)
    d.pos[d.node]=d.start.map((v,i)=>M.clamp(Math.round(v+at[i]-d.at[i]),-100000,100000))
    paintGraph(d.m,d.pos)
  }else if(d.type==='link'){
    const [x,y]=atGraph(e),a=d.start[0]+M.box.w/2,b=d.start[1]+M.box.h
    el('guide').setAttribute('d',`M${a} ${b} C${a} ${b+46} ${x} ${y-46} ${x} ${y}`)
  }else if(d.type==='widget'||d.type==='resize'){
    const a=atWidget(e),unit=s.snap&&!e.altKey?4:1
    const [x,y,w,h]=d.start
    const X=Math.round((a[0]-d.at[0])/unit)*unit,Y=Math.round((a[1]-d.at[1])/unit)*unit
    const args=d.type==='widget'?[x+X,y+Y,w,h]:[x,y,w+X,h+Y]
    M.setRect(d.m.layout[d.i],...args)
    refreshHud(d.m)
  }else if(d.type==='key'||d.type==='scrub'){
    const t=track(d.m)
    let f=atFrame(e,t)
    if(d.type==='key'){
      const k=t.keys[s.sel]
      f=Math.min(f,t.duration-(k.frames||0));k.at=f
      $('button[data-key="'+s.sel+'"]').style.left=f/t.duration*100+'%'
    }
    seek(f,t)
  }
}
function end(e){
  if(!drag||e.pointerId!==drag.id)return
  const d=drag;drag=null
  if(el('editor').hasPointerCapture(e.pointerId))el('editor').releasePointerCapture(e.pointerId)
  if(e.type==='pointercancel'){s.wire=null;draw();return}
  if(d.type==='link'){
    const id=document.elementFromPoint(e.clientX,e.clientY)?.closest('[data-node]')?.dataset.node
    if(id&&id!==d.node){s.wire=null;change(m=>M.link(tree(m),d.node,id))}
    else s.wire=d.moved?null:d.node
  }else if(d.type==='pan'&&!d.moved){s.wire=null;s.sel=''}
  else if(d.moved){
    if(d.type==='node')change(m=>layout(m,d.pos),['editor'])
    if(d.type==='widget'||d.type==='resize')change(m=>{m.layout[d.i]=d.m.layout[d.i]})
    if(d.type==='key')change(m=>{track(m).keys[s.sel].at=track(d.m).keys[s.sel].at})
  }
  draw()
}
document.addEventListener('pointerdown',e=>attempt(()=>begin(e)))
document.addEventListener('pointermove',e=>{if(drag)attempt(()=>move(e))})
for(const k of ['pointerup','pointercancel'])document.addEventListener(k,e=>{if(drag)attempt(()=>end(e))})
el('editor').addEventListener('wheel',e=>{
  if(e.target.closest('#graph')&&!drag){e.preventDefault();zoom(e.deltaY<0?1.12:1/1.12,e.clientX,e.clientY)}
},{passive:false})

let paletteDrag=null
document.addEventListener('dragstart',e=>{
  const b=e.target.closest('#palette [draggable=true]')
  if(!b)return
  paletteDrag={a:b.dataset.a,v:b.dataset.v}
  e.dataTransfer.effectAllowed='copy';e.dataTransfer.setData('text/plain',b.textContent)
})
document.addEventListener('dragend',()=>paletteDrag=null)
el('editor').addEventListener('dragover',e=>{if(paletteDrag)e.preventDefault()})
el('editor').addEventListener('drop',e=>attempt(()=>{
  if(!paletteDrag)return
  e.preventDefault()
  stop()
  const {a,v}=paletteDrag;paletteDrag=null
  if(a==='addNode'&&el('graph'))addNode(v,atGraph(e))
  if(a==='addWidget'&&el('hud'))addWidget(v,atWidget(e))
  if(a==='addKey'&&el('ruler'))addKey(v,e.target.closest('.sequencer')?atFrame(e,track(model())):s.frame)
  draw()
}))
function keydown(e){
  if(el('screenPreview')?.open)return
  if(closeDialog){
    if(e.key==='Enter'){e.preventDefault();closeDialog(e.target.dataset.a!=='close')}
    return
  }
  if(s.busy||!s.base||s.ended)return
  const ctrl=e.ctrlKey||e.metaKey
  const k=e.key.toLowerCase(),src=e.target.id==='source',field=e.target.matches('input,textarea,select')
  function run(a){e.preventDefault();action(a).catch(err=>info(err.message,true))}
  if(k==='escape'&&(drag||s.wire)){drag=null;s.wire=null;draw();return}
  if(drag)return
  if((ctrl&&(k==='s'||k==='enter'))||k==='f5'){
    if(field&&!src)e.target.blur()
    return run(k==='s'?'save':k==='enter'?'check':'play')
  }
  if(src&&e.key==='Tab'&&!e.target.readOnly){
    e.preventDefault()
    const t=e.target;t.setRangeText('  ',t.selectionStart,t.selectionEnd,'end');codeEdit(e);return
  }
  if(field){
    if(k==='enter'&&e.target.matches('input'))e.target.blur()
    return
  }
  if(ctrl&&k==='z')return run(e.shiftKey?'redo':'undo')
  if(ctrl&&k==='y')return run('redo')
  if(ctrl&&k==='d'&&['ui','timeline'].includes(s.tab))return run('duplicate')
  if(k==='delete'&&['tree','ui','timeline'].includes(s.tab))return run('del')
  if(k==='f'&&!ctrl&&s.tab==='tree')return run('fit')
  if(k===' '&&s.tab==='timeline')return run('animate')
  if(k==='enter'&&e.target.dataset.node){
    s.sel=e.target.dataset.node;draw();return
  }
  const d={arrowup:[0,-1],arrowdown:[0,1],arrowleft:[-1,0],arrowright:[1,0]}[k]
  if(d&&s.tab==='ui'&&s.sel>=0){
    e.preventDefault()
    change(m=>{
      const w=m.layout[s.sel],[x,y]=M.rect(w),n=e.shiftKey?10:1
      M.setRect(w,x+n*d[0],y+n*d[1])
    });draw()
  }
  if(d&&s.tab==='timeline'&&el('scene')){
    e.preventDefault();stop();seek(s.frame+d[0]*(e.shiftKey?5:1));draw()
  }
}
document.addEventListener('keydown',e=>attempt(()=>keydown(e)))
window.addEventListener('resize',()=>{if(el('graph')){s.view=null;paintGraph()}fitHud()})
window.addEventListener('beforeunload',e=>{if(s.dirty&&!s.ended){e.preventDefault();e.returnValue=''}})
try{
  load(await api('open'));draw()
}catch(e){
  el('editor').innerHTML='<div class="empty"><strong>无法读取项目</strong><p>'+V.esc(e.message)+'</p><p>请从启动窗口重新打开本地链接。</p></div>'
}

// A read-only projection of the current unsaved layout. Dimensions and
// selection are local editor state and never enter the project or undo tape.
let previewSettings={w:1280,h:720,right:168,bar:32}
function previewHUD(){
  const widgets=model().layout
  let waiting=widgets[s.sel]?.show_if==="house.respawn"
  const presets=[[1024,768],[1280,720],[1920,1080],[2560,1080]]
  const d=document.createElement('dialog')
  d.id='screenPreview';d.setAttribute('aria-label','多尺寸预览')
  const sizes=[['w','窗口宽',320,8192],['h','窗口高',240,4320],['right','侧栏宽',0,2048],['bar','底栏高',0,1024]]
  d.innerHTML=`<div><strong>多尺寸预览</strong><nav class="view-state" aria-label="示例状态"><button type="button" data-wait="no">单位在场</button><button type="button" data-wait="yes">等待重生</button></nav><button type="button" data-back aria-label="关闭预览">${V.icon('close')}</button></div>
    <section class="screens">
    ${presets.map(([x,y])=>`<button type="button" data-screen="${x}x${y}">${x} × ${y}</button>`).join('')}
    <span></span>${sizes.map(([k,name,min,max])=>`<label>${name}<input type="number" min="${min}" max="${max}" value="${previewSettings[k]}" data-measure="${k}" required></label>`).join('')}
    </section>
    <section class="view-content">
      <section class="view-stage dots"><section class="view-frame"></section></section>
      <aside><strong data-summary></strong><section data-list></section></aside>
    </section>
    <div><small>坐标以战场左上角为原点。按当前图层显示，数据和单位位置为示意值。</small>
      <button type="button" class="plain" data-back>返回编辑</button></div>`
  const find=selector=>d.querySelector(selector)
  const stage=find('.view-stage'),frame=find('.view-frame')
  const inputs=Array.from(d.querySelectorAll('[data-measure]'))
  const close=()=>d.close()
  const presetsUI=[...d.querySelectorAll('[data-screen]')]
  const fit=()=>{
    const z=Math.min(1,(stage.clientWidth-34)/previewSettings.w,(stage.clientHeight-34)/previewSettings.h)
    frame.style.transform='translate(-50%,-50%) scale('+Math.max(.01,z)+')'
  }
  function render(){
    const cfg=Object.fromEntries(inputs.map(input=>[input.dataset.measure,input.valueAsNumber]))
    const {w,h,right,bar}=cfg,width=w-right,height=h-bar
    if(inputs.some(i=>!i.validity.valid)||width<1||height<1){
      find('[data-summary]').textContent='请检查尺寸'
      find('[data-list]').textContent='窗口宽高须大于侧栏和底栏，并使用范围内的整数。'
      frame.style.visibility='hidden'
      return
    }
    previewSettings=cfg
    for(const b of presetsUI)b.classList.toggle('active',b.dataset.screen===w+'x'+h)
    const scale=M.previewScale(width,height)
    for(const button of d.querySelectorAll('[data-wait]'))button.classList.toggle('active',(button.dataset.wait==='yes')===waiting)
    const state={...s,sel:null,waiting},rows=[]
    let clipped=0
    const content=widgets.map((widget,i)=>{
      if(!V.visibleWidget(widget,i,state))return ''
      const rect=M.screenRect(widget,width,height)
      const [x,y,bw,bh]=rect
      const outside=widget.kind!=='world'&&(x<0||y<0||x+bw>width||y+bh>height)
      if(outside)clipped++
      const label=widget.kind==='world'?'跟随单位':('X '+x+'   Y '+y+'    '+bw+' × '+bh)
      rows.push({i,outside,html:`<button type="button" data-find="${i}" class="${outside?'warn':''}" title="返回编辑此控件"><span>${V.esc(widget.id)}</span><small>${outside?'越界 · ':''}${label}</small></button>`})
      return V.drawWidget(widget,i,state,rect)
    }).join('')
    const percent=Number((scale/10).toFixed(1))+'%'
    frame.style.cssText=`width:${w}px;height:${h}px`
    frame.innerHTML=`<section class="iso" style="width:${width}px;height:${height}px">
        ${V.hudBackdrop}${content}</section>
        ${right?`<i class="view-side" style="width:${right}px">${right>=70?'侧栏':''}</i>`:''}
        ${bar?`<i class="view-strip" style="width:${width}px;height:${bar}px">${bar>=22&&width>=100?'指令栏':''}</i>`:''}`
    fit()
    find('[data-summary]').innerHTML=`战场 ${width} × ${height}<br><small>控件缩放 ${percent} · ${clipped?'越界 '+clipped+' 项':'无越界'}</small>`
    find('[data-list]').innerHTML=rows.sort((a,b)=>Number(b.outside)-Number(a.outside)).map(v=>v.html).join('')||'当前无可见控件'
    for(const b of d.querySelectorAll('[data-find]')){
      const mark=active=>find('[data-widget="'+b.dataset.find+'"]')?.classList.toggle('lit',active)
      b.onmouseenter=b.onfocus=()=>mark(true)
      b.onmouseleave=b.onblur=()=>mark(false)
      b.onclick=()=>{s.sel=Number(b.dataset.find);close();draw()}
    }
  }
  for(const b of d.querySelectorAll('[data-wait]'))b.onclick=()=>{waiting=b.dataset.wait==='yes';render()}
  for(const el of inputs)el.addEventListener('input',render)
  for(const b of presetsUI)b.onclick=()=>{
    const [w,h]=b.dataset.screen.split('x')
    inputs[0].value=w;inputs[1].value=h
    render()
  }
  for(const b of d.querySelectorAll('[data-back]'))b.onclick=close
  const observer=new ResizeObserver(fit)
  d.onclose=()=>{observer.disconnect();d.remove()}
  document.body.append(d)
  d.showModal();observer.observe(stage);render()
}
