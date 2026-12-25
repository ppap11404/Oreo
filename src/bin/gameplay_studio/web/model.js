// Pure, DOM-independent authorship operations. Graphics and the undo history
// never become part of game.json. This module runs without a build step.
export const categories = ['流程控制','条件判断','单位行动','扩展']
export const nodes = {
  selector:['选择器',0,'branch','从左到右尝试，遇到成功或运行中的分支就返回。',{children:[]}],
  sequence:['顺序执行',0,'order','依次执行子节点。失败即停止，运行中则保留进度。',{children:[]}],
  not:['取反',0,'swap','反转子节点的成功和失败，运行中保持不变。',{children:[]}],
  cooldown:['冷却',0,'timer','子节点成功后，冷却期间直接返回失败。',{children:[],frames:90}],
  wait:['等待',0,'clock','等待指定模拟帧数，下一次评估时继续。',{frames:15}],
  healthBelow:['生命低于',1,'heart','当前生命占最大生命的百分比严格低于阈值。',{percent:35}],
  findEnemy:['搜索敌人',1,'scan','搜索视野内的敌人，把最近的目标写入黑板。距离相同时取较小的对象编号。',{radius:7}],
  hasTarget:['目标存活',1,'focus','检查黑板中的目标仍然有效。',{}],
  inRange:['目标在范围内',1,'range','根据单位和当前目标的位置判定距离。',{radius:6}],
  attack:['攻击目标',2,'cross','向单位下达攻击当前目标的命令。',{}],
  move:['移动至',2,'arrow','移动到黑板中的目标位置。',{point:'goal'}],
  attackMove:['攻击移动',2,'navigate','前往目的地，沿途自动接敌。',{point:'goal'}],
  guard:['警戒',2,'shield','在原地保持警戒。',{}],
  hunt:['主动索敌',2,'scan','下达由引擎执行的主动搜索指令。',{}],
  play:['播放时间轴',3,'timeline','立即启动当前插件的一条时间轴。',{name:'pulse'}],
  condition:['脚本条件',3,'code','调用 AI.register 注册的判断函数。',{name:'check'}],
  action:['脚本动作',3,'code','调用 AI.register 注册的动作函数。',{name:'act'}]
}
export const keys={
  anim:['动画','image',{asset:'EXPLOLRG'}],
  particle:['粒子','spark',{asset:'SmokeySys'}],
  voxel:['体素动画','cube',{asset:'PIECE'}],
  light:['闪光','sun',{size:'medium'}],
  scale:['缩放','expand',{anchor:'actor',frames:15,from:125,to:100}],
  rotate:['旋转','undo',{anchor:'actor',frames:15,from:0,to:90}],
  alpha:['不透明度','eye',{anchor:'actor',frames:15,from:100,to:50}],
  afterimage:['残影','layers',{anchor:'actor',frames:15,from:52}],
  event:['事件','bolt',{name:'impact',value:1}]
}
export const widgets={
  panel:['面板','panel',{w:240,h:125,background:'#0E222EEF',color:'#466979'}],
  label:['文字','text',{w:144,h:26,text:'新建文字'}],
  button:['按钮','click',{w:108,h:36,text:'指令',background:'#143244'}],
  bar:['进度条','bar',{w:164,h:10,bind:'health',maximum:'strength',background:'#173744'}],
  cooldown:['冷却条','timer',{w:108,h:7,command:'pulse'}],
  world:['单位标签','focus',{w:90,h:22,x:0,y:-44,bind:'health',text:'生命 {value}'}],
  grid:['网格','grid',{w:204,h:80,columns:3,rows:2,drag:true,items:['A','B','C','D','E','F']}],
  list:['列表','list',{w:140,h:104,rows:3,items:['一','二','三','四']}],
  image:['图片','image',{w:64,h:64}]
}
export const anchors={'top-left':'左上','top':'上方居中','top-right':'右上','center':'居中','bottom-left':'左下','bottom':'下方居中','bottom-right':'右下'}
export const points={home:'起始位置',goal:'任务地点',target:'当前目标'}
export const themes=['#66e1bd','#f6bc6a','#81bafb','#c397ff']
export const bounds={width:1096,height:720}
export const box={w:184,h:80,dx:216,dy:151}
export const clone=v=>structuredClone(v)
export const clamp=(v,lo,hi)=>Math.max(lo,Math.min(hi,v))
export const validId=k=>/^[A-Za-z][A-Za-z0-9_.-]{0,47}$/.test(k)
export const own=(o,k)=>o!=null && Object.hasOwn(o,k)
export const item=(o,k)=>own(o,k)?o[k]:undefined
export function unique(prefix,used){
  if(!used.includes(prefix))return prefix
  for(let i=2;;i++)if(!used.includes(prefix+i))return prefix+i
}
export const group=n=>!!n && Array.isArray(n.children)
export const parent=(t,id)=>t.nodes.find(n=>n.children?.includes(id))
export const node=(t,id)=>t?.nodes?.find(n=>n.id===id)
export function makeNode(t,kind,tracks){
  if(!own(nodes,kind))throw Error('未知节点')
  if(t.nodes.length>=128)throw Error('每棵行为树可包含 128 个节点')
  const n={id:unique(kind,t.nodes.map(v=>v.id)),kind,...clone(nodes[kind][4])}
  if(kind==='play')n.name=Object.keys(tracks||{})[0]||'pulse'
  t.nodes.push(n)
  return n
}
export function detach(t,id){
  for(const n of t.nodes)if(group(n))n.children=n.children.filter(c=>c!==id)
}
export function link(t,from,to){
  const a=node(t,from)
  if(!group(a)||!node(t,to))throw Error('请选择有输出端口的父节点和一个子节点')
  if(from===to||t.root===to)throw Error('根节点不能挂在其他节点下面')
  if(a.children.includes(to))return
  if(a.children.length>=(['cooldown','not'].includes(a.kind)?1:24))throw Error('该节点已没有空余分支')
  const seen=new Set()
  for(let id=from;id!=null;id=parent(t,id)?.id){
    if(id===to||seen.has(id))throw Error('这条连线会形成循环')
    seen.add(id)
  }
  detach(t,to)
  a.children.push(to)
}
export function rename(t,n,id,positions){
  if(id===n.id)return
  if(!validId(id)||node(t,id))throw Error('请使用唯一的英文标识，以字母开头，最长 48 个字符')
  for(const q of t.nodes)if(group(q))q.children=q.children.map(x=>x===n.id?id:x)
  if(t.root===n.id)t.root=id
  if(positions&&own(positions,n.id)){positions[id]=positions[n.id];delete positions[n.id]}
  n.id=id
}
// Place leaves in execution order, then center a parent over its children.
// A half-finished or disconnected tree remains editable until validation.
export function arrange(t){
  const pos=Object.create(null), seen=new Set()
  let next=0
  function visit(id,d){
    const n=node(t,id)
    if(!n||seen.has(id)||d>128)return null
    seen.add(id)
    const kids=group(n)?n.children.map(k=>visit(k,d+1)).filter(x=>x!=null):[]
    const x=kids.length?(kids[0]+kids.at(-1))/2:next++*box.dx
    pos[id]=[Math.round(x),d*box.dy]
    return x
  }
  visit(t.root,0)
  for(const n of t.nodes)if(!parent(t,n.id))visit(n.id,0)
  for(const n of t.nodes)visit(n.id,0)
  return pos
}
export function places(t,positions){
  const pos=arrange(t)
  for(const id of Object.keys(pos)){
    const p=item(positions,id)
    if(Array.isArray(p)&&p.length===2&&p.every(n=>Number.isFinite(n)&&Math.abs(n)<=100000))pos[id]=p.slice()
  }
  return pos
}
export function fit(rect,positions){
  const coords=Object.values(positions)
  if(!coords.length)return {x:24,y:55,z:1}
  const xs=coords.map(p=>p[0]),ys=coords.map(p=>p[1])
  const left=Math.min(...xs),top=Math.min(...ys)
  const w=Math.max(...xs)+box.w-left,h=Math.max(...ys)+box.h-top
  const z=clamp(Math.min((rect.width-68)/w,(rect.height-112)/h),.1,1.2)
  return {x:(rect.width-z*w)/2-z*left,y:(rect.height-z*h)/2-z*top-9,z}
}
export function newKey(track,kind,at){
  if(!own(keys,kind)||track.keys.length>=256)throw Error('关键帧类型无效或已达到 256 个关键帧')
  const k={at:clamp(at,0,track.duration),kind,anchor:'cell',...clone(keys[kind][2])}
  if(k.frames){
    k.at=Math.min(k.at,track.duration-1)
    k.frames=Math.max(1,Math.min(k.frames,track.duration-k.at))
  }
  track.keys.push(k)
  return k
}
export function rect(w){
  const x=w.x||0,y=w.y||0,a=w.kind==='world'?'center':w.anchor||'top-left'
  const rw=bounds.width-w.w,rh=bounds.height-w.h
  return [a.endsWith('right')?rw-x:['center','bottom','top'].includes(a)?Math.floor(rw/2)+x:x,
    a.startsWith('bottom')?rh-y:a==='center'?Math.floor(rh/2)+y:y,w.w,w.h]
}
export function setRect(w,x,y,width=w.w,height=w.h){
  w.w=clamp(Math.round(width),1,4096);w.h=clamp(Math.round(height),1,4096)
  const [left,top]=rect({...w,x:0,y:0}),a=w.kind==='world'?'center':w.anchor||'top-left'
  w.x=clamp(Math.round(a.endsWith('right')?left-x:x-left),-4096,4096)
  w.y=clamp(Math.round(a.startsWith('bottom')?top-y:y-top),-4096,4096)
}
// The simulation supports signed i64. Never round a value when a visual
// edit or "format" would reserialize an entire JSON file in the browser.
// A developer can still edit and save the original text in the source tab.
export function parseForEditing(text){
  return JSON.parse(text,(_key,v,ctx)=>{
    if(typeof v==='number'&&(!Number.isSafeInteger(v)||(ctx?.source&&/[.eE]/.test(ctx.source))))
      throw Error('此文件包含非整数或超出可视化编辑精度的值。请在源码页直接修改并保存。')
    return v
  })
}
export function getData(p){
  const parse=(k,defaultValue)=>{
    if(!own(p.sources,k))return defaultValue
    try{return parseForEditing(p.sources[k])}
    catch(e){throw Error(`${p.names[k]||'studio.json'} · ${e.message}`)}
  }
  const data=parse('data',{}),layout=parse('layout',[]),editor=parse('editor',{})
  if(!Array.isArray(layout)||!data||Array.isArray(data)||typeof data!=='object'||
    !editor||Array.isArray(editor)||typeof editor!=='object')throw Error('game.json 应为对象，ui.json 应为控件数组')
  const record=v=>v&&typeof v==='object'&&!Array.isArray(v)
  for(const w of layout){
    if(!record(w)||typeof w.id!=='string'||typeof (w.kind??'label')!=='string'||
       typeof (w.anchor??'')!=='string'||![w.x??0,w.y??0,w.w,w.h].every(Number.isSafeInteger)||
       (w.items!=null&&!Array.isArray(w.items)))throw Error('请在源码页检查控件标识、类型、锚点和尺寸')
  }
  for(const t of Object.values(data.behaviors||{})){
    if(!record(t)||!Array.isArray(t.nodes)||t.nodes.length>128||
      t.nodes.some(n=>!record(n)||typeof n.id!=='string'||typeof n.kind!=='string'||
        (n.children!=null&&(!Array.isArray(n.children)||n.children.length>24||n.children.some(c=>typeof c!=='string')))))
      throw Error('请检查行为树的 nodes、id、kind 和 children')
  }
  for(const t of Object.values(data.timelines||{})){
    if(!record(t)||!Array.isArray(t.keys)||t.keys.length>256||
       t.keys.some(k=>!record(k)||typeof k.kind!=='string'||!Number.isSafeInteger(k.at)))
      throw Error('请检查时间轴的 keys、kind 和 at')
  }
  return {data,layout,editor}
}
export const stringify=v=>JSON.stringify(v,null,2)+'\n'
export function patchSource(p,project){
  for(const [k,v] of Object.entries(project)){
    if(!own(p.sources,k))throw Error('该插件没有声明 '+k+' 文件，请先编辑 plugin.toml')
    if(JSON.stringify(JSON.parse(p.sources[k]))!==JSON.stringify(v))p.sources[k]=stringify(v)
  }
}
export function changes(base,plugins){
  const edits=[]
  plugins.forEach((p,i)=>{
    for(const [role,text] of Object.entries(p.sources)){
      if(base.plugins[i].sources[role]!==text)edits.push({folder:p.folder,role,text})
    }
  })
  return {revision:base.revision,edits}
}

// Match gameplay.rs::locate exactly. The sidebar and command bar have
// already been removed. Both languages truncate signed division toward zero.
export function previewScale(width,height){
  return clamp(Math.trunc(Math.min(width*1000/bounds.width,height*1000/bounds.height)),780,1500)
}
export function screenRect(w,width,height){
  const factor=previewScale(width,height)
  const scale=n=>Math.trunc(n*factor/1000)
  let left=scale(w.x||0),top=scale(w.y||0)
  const a=w.anchor||'top-left',ww=Math.max(1,scale(w.w)),hh=Math.max(1,scale(w.h))
  if(w.kind==='world'){
    // Only the selected unit's representative point is known in the editor.
    return [Math.trunc((width-w.w)/2)+(w.x||0),Math.trunc((height-w.h)/2)+(w.y||0),w.w,w.h]
  }
  if(a.endsWith('right')) left=width-ww-left
  else if(['center','top','bottom'].includes(a)) left+=Math.trunc((width-ww)/2)
  if(a.startsWith('bottom')) top=height-hh-top
  else if(a==='center') top+=Math.trunc((height-hh)/2)
  return [left,top,ww,hh]
}
