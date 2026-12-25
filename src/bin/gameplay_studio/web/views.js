import {nodes,keys,categories,widgets,anchors,points,themes,box,node,parent,group,clamp,own,item,rect,places} from './model.js'

const paths={
  tree:'M9 3h6v5H9zM2 16h7v5H2zm13 0h7v5h-7zM12 8v4m-7 4v-4h14v4',
  timeline:'M3 5h18M3 19h18M4 12h4m8 0h4m-8-4 4 4-4 4-4-4z',
  ui:'M3 4h18v16H3zM3 9h18M10 9v11',
  mode:'M4 6h4m4 0h8M4 12h10m4 0h2M4 18h2m4 0h10M8 4h4v4H8zm6 6h4v4h-4zm-8 6h4v4H6z',
  code:'M7 6l-6 6 6 6M17 6l6 6-6 6M14 4l-4 16',
  check:'M21 11v1a9 9 0 1 1-5.6-8.3M8 11l4 4L22 4',
  undo:'M9 4 3 10l6 6M3 10h12a6 6 0 0 1 0 12',
  redo:'M15 4l6 6-6 6m6-6H9a6 6 0 0 0 0 12',
  save:'M4 3h13l4 4v14H3V3zM7 3v6h9V3M7 21v-8h10v8',
  export:'M12 3v12m-5-5 5 5 5-5M4 15v5h16v-5',
  play:'M6 3l14 9-14 9z',pause:'M8 4v16M16 4v16',stop:'M5 5h14v14H5z',
  plus:'M12 5v14M5 12h14',minus:'M5 12h14',close:'M5 5l14 14M19 5 5 19',
  up:'M6 14l6-6 6 6',down:'M6 10l6 6 6-6',right:'M10 6l6 6-6 6',
  fit:'M3 9V3h6m6 0h6v6m0 6v6h-6m-6 0H3v-6M9 9h6v6H9z',
  layout:'M3 3h6v6H3zm12 0h6v6h-6zM3 15h6v6H3zm12 0h6v6h-6z',
  trash:'M3 6h18M9 3h6M5 6l1 15h12l1-15m-9 4v7m4-7v7',
  copy:'M8 8h13v13H8zM3 16V3h13',
  branch:'M12 3v7m-8 7v-5l8-2 8 2v5M1 14l3 3 3-3m10 0 3 3 3-3',
  order:'M3 7h6m-3-3 3 3-3 3m5 2h9m-3-3 3 3-3 3M3 17h6m-3-3 3 3-3 3',
  swap:'M3 8h17l-4-4m5 12H4l4 4',timer:'M9 2h6m-3 3a8 8 0 1 0 .1 0M12 13l3-4m3-3 2-2',
  clock:'M12 3a9 9 0 1 0 .1 0M12 7v6l3 2',
  heart:'M12 21 4 13C-2 5 7 0 12 7c5-7 14-2 8 6z',
  scan:'M3 8V4h5m8 0h5v4M3 16v4h5m8 0h5v-4M12 8a4 4 0 1 0 .1 0M1 12h6m10 0h6',
  focus:'M3 8V3h5m8 0h5v5m0 8v5h-5m-8 0H3v-5M9 12h6m-3-3v6',
  range:'M12 3a9 9 0 1 0 9 9M12 7a5 5 0 1 0 5 5M12 12l9-9',
  cross:'M12 4a8 8 0 1 0 .1 0M12 1v6m0 10v6M1 12h6m10 0h6M12 12h.1',
  arrow:'M4 20 19 5M7 5h12v12',navigate:'M12 2 3 21l9-5 9 5z',
  shield:'M12 3 4 6v6q0 6 8 10 8-4 8-10V6z',spark:'M11 3l2 7 7 2-7 2-2 7-2-7-7-2 7-2zM19 2v5m-2-2h5',
  image:'M3 4h18v16H3zM3 16l6-6 7 7 3-3 2 3M16 7a1 1 0 1 0 .1 0',
  cube:'M12 2 3 7v10l9 5 9-5V7zM3 7l9 5 9-5m-9 5v10',
  sun:'M12 7a5 5 0 1 0 .1 0M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1 1m12 12 1 1M5 19l1-1M18 6l1-1',
  expand:'M14 4h6v6m0-6-7 7M4 14v6h6m-6 0 7-7',
  eye:'M2 12Q12-2 22 12 12 26 2 12M12 9a3 3 0 1 0 .1 0',
  layers:'M12 3 2 8l10 5 10-5zM2 12l10 5 10-5M2 16l10 5 10-5',
  bolt:'M14 2 4 14h7l-1 8 10-12h-7z',
  panel:'M3 4h18v16H3zM9 4v16',text:'M4 8V4h16v4M12 4v16m-4 0h8',
  click:'M5 4 20 12l-7 2-2 7z',bar:'M2 8h20v8H2zm3 3v2m3-2v2m3-2v2m3-2v2',
  grid:'M3 3h18v18H3zM3 9h18M3 15h18M9 3v18M15 3v18',
  list:'M4 6h1m4 0h11M4 12h1m4 0h11M4 18h1m4 0h11',
  help:'M12 3a9 9 0 1 0 .1 0M9 9c0-4 7-4 6 0-.4 2-3 2-3 5m0 3h.1',
  file:'M5 3h9l5 5v13H5zM14 3v6h5m-11 4h8m-8 4h5',
  refresh:'M20 6v5h-5M4 18v-5h5M20 11A8 8 0 0 0 5 8m-1 5a8 8 0 0 0 15 3',
  folder:'M3 5h7l2 3h9v12H3z',disconnect:'M4 4l16 16M15 6l2-2a3 3 0 0 1 4 4l-4 4m-8 6-2 2a3 3 0 0 1-4-4l4-4',
  loop:'M3 11V8h14l-3-3m7 8v3H7l3 3',info:'M12 3a9 9 0 1 0 .1 0M12 11v5m0-9v.5',
  exit:'M10 3H4v18h6M9 12h12l-4-4m4 4-4 4'
}
export const esc=v=>String(v??'').replace(/[&<>"']/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'})[c])
export const icon=(id,size=17)=>`<svg width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="${item(paths,id)||paths.cube}"/></svg>`
export const btn=(action,i,text='',title='',extra='',cls='')=>`<button type="button" data-a="${action}" class="${cls}" title="${esc(title||text)}" aria-label="${esc(title||text)}" ${extra}>${i?icon(i):''}${text?`<span>${esc(text)}</span>`:''}</button>`
const options=(values,k)=>Object.entries(values).map(([v,label])=>`<option value="${esc(v)}" ${String(k)===v?'selected':''}>${esc(label)}</option>`).join('')
export const select=(id,v,values,title='')=>`<select data-pick="${id}" title="${esc(title)}" aria-label="${esc(title||id)}">${options(values,v)}</select>`
const vals=arr=>Object.fromEntries(arr.map(id=>[id,id]))
const col=i=>themes[i]||themes[0]
const tabNames={tree:'行为树',timeline:'时间轴',ui:'界面',mode:'模式',code:'源码'}
const ico={tree:'tree',timeline:'timeline',ui:'ui',mode:'mode',code:'code'}
export const codeNames={data:'玩法数据',layout:'界面布局',simulation:'模拟逻辑',presentation:'界面逻辑',manifest:'插件清单'}
const disabled=v=>v?'disabled':''
const val=v=>`data-v="${esc(v)}"`
const on=v=>v?'active':''
const color=v=>/^#[a-fA-F0-9]{6}([a-fA-F0-9]{2})?$/.test(v)?v:'#7cccdc'
const nInfo=n=>item(nodes,n.kind) || ['未知节点',3,'help','请检查源码',{}]
const kInfo=k=>item(keys,k.kind)||['未知','help',{}]
const wInfo=w=>item(widgets,w.kind||'label')||['未知','help',{}]
const rule='<i class="rule"></i>'
export function head(s,p){
  return `<div class="brand"><svg viewBox="0 0 36 36" width="32" height="32" fill="none" aria-hidden="true"><path fill="#6be3c2" fill-rule="evenodd" d="M18 1 33 9v18l-15 8-15-8V9ZM18 8 9 13v10l9 5 9-5V13Z"/><path fill="#a4f0dc" d="M18 12 24 15.5 18 19 12 15.5Z"/><path fill="#30b790" d="M18 19 24 15.5v6L18 25Z"/><path fill="#52d4ae" d="M18 19 12 15.5v6l6 3.5Z"/></svg><strong>OREO</strong><b>玩法工坊</b></div>${rule}
  <div class="project"><div>${icon('folder',15)}<strong>${esc(s.base.name)}</strong></div>
  ${select('plugin',s.index,Object.fromEntries(s.plugins.map((v,i)=>[i,v.id])),'当前插件')}</div>
  <span id="saved"></span><div class="spacer"></div>
  <div class="actions">${btn('undo','undo','','撤销   Ctrl+Z',disabled(!s.undo.length),'ghost')}${btn('redo','redo','','重做   Ctrl+Y',disabled(!s.redo.length),'ghost')}${rule}
  ${btn('check','check','校验','校验全部插件   Ctrl+Enter','','ghost tight')}${btn('save','save','保存','校验并保存   Ctrl+S','','plain')}${btn('export','export','导出','生成独立玩法包','','plain tight')}${btn('play','play','试玩',s.base.playable?'选择地图后直接进入对局   F5':'从游戏目录使用 --game 打开可启用试玩',disabled(!s.base.playable),'primary')}</div>`
}
export function nav(s){
  return Object.entries(tabNames).map(([k,v])=>btn('tab',ico[k],v,v,val(k),on(k===s.tab))).join('')+
  `<div class="spacer"></div>${btn('refresh','refresh','','重新读取磁盘项目')}${btn('help','help','','使用帮助与快捷键')}${btn('exit','exit','','关闭本地工坊服务')}`
}
const title=(name,extra='',desc='')=>`<div class="section-title"><b>${name}</b>${extra}</div>${desc?`<p class="hint">${esc(desc)}</p>`:''}`
const sub=(name,n='')=>`<div class="sub"><span>${name}</span><small>${esc(n)}</small></div>`
const field=(label,field,v,kind='text',opts='')=>`<label class="field ${kind==='checkbox'?'switch':''}"><span>${esc(label)}</span>${typeof kind==='object'?
  `<select data-f="${field}">${options(kind,v)}</select>`:kind==='textarea'?
  `<textarea rows="3" data-f="${field}">${esc(v)}</textarea>`:
  `<input type="${kind}" data-f="${field}" ${kind==='checkbox'?(v?'checked':''):`value="${esc(v)}"`} ${opts}>`}</label>`
const num=(label,k,v,min=-2147483648,max=2147483647)=>field(label,k,v,'number',`min="${min}" max="${max}" step="1"`)
const pair=(a,b)=>`<div class="pair">${a}${b}</div>`
const msg=(name,text)=>`<div class="tip">${icon('info',16)}<span><b>${esc(name)}</b>${esc(text)}</span></div>`
const buttons=(...btns)=>`<div class="props-buttons">${btns.join('')}</div>`
export const empty=(title,detail,act='code')=>`<div class="empty">${icon('layers',37)}<strong>${esc(title)}</strong><p>${esc(detail)}</p>${btn(act,act==='code'?'code':'plus',act==='code'?'查看源码':'新建','','','plain')}</div>`
const panel=(title,info,actions='')=>`<div class="bar"><h2>${esc(title)}</h2><small>${esc(info)}</small><div class="spacer"></div>${actions}</div>`
const paletteItem=(action,k,label,i,hint,c)=>`<button class="tile" data-a="${action}" ${val(k)} style="--tone:${c}" title="${esc(hint)}" draggable="true">${icon(i,16)}<span>${label}</span>${icon('plus',14)}</button>`
const drop=()=>btn('collapse','panel','','收起或展开左侧栏','','ghost')
export const toolbar=(s,name,body='',right='')=>`<div class="tools">${drop()}${rule}<b>${name}</b>${body}<div class="spacer"></div>${right}</div>`
const resourceTools=(s,v,defs,txt)=>toolbar(s,txt,select('document',v,vals(Object.keys(defs)),txt)+btn('addDoc','plus','','新建'+txt),
  btn('cloneDoc','copy','','复制'+txt,disabled(!v)) + btn('delDoc','trash','','删除'+txt,disabled(!v),'ghost'))
export function status(s,p,extra){
  return `<span class="dot"></span>本地项目<span class="sep">/</span><b>${esc(p.folder)}</b><span>v${esc(p.version)}</span><span class="sep">/</span>${esc(extra)}<div class="spacer"></div>${btn('help','help','操作提示')}<span class="sep">/</span><small>GAMEPLAY SDK &nbsp; 1.0</small>`
}

const brief=n=>{
  if(group(n))return ['not','cooldown'].includes(n.kind)?(n.kind==='not'?'反转结果':n.frames+' 帧'):n.children.length+' 个分支'
  if(n.radius)return n.radius+' 格'
  if(n.percent!=null)return '低于 '+n.percent+'%'
  if(n.point)return item(points,n.point)||n.point
  if(n.frames)return n.frames+' 帧'
  return n.name||({attack:'当前目标',hunt:'自主追猎',guard:'原地守卫',hasTarget:'检查目标'}[n.kind]||n.kind)
}
export function tree(s,m){
  const defs=m.data.behaviors||{}, t=item(defs,s.tree)
  let left=title('节点库',`<small>${Object.keys(nodes).length}</small>`)+`<div class="lib">`
  categories.forEach((name,i)=>{
    const list=Object.entries(nodes).filter(([,n])=>n[1]===i)
    left+=sub(name,list.length)+list.map(([k,n])=>paletteItem('addNode',k,n[0],n[2],n[3],col(i))).join('')
  })
  left+='</div>'
  const toolbar=resourceTools(s,s.tree,defs,'行为树')
  if(!t)return [left,toolbar+empty('创建第一棵行为树','在模拟脚本中通过 AI.start 启动。','addDoc'),title('节点属性'),'尚无行为树']
  if(!Array.isArray(t.nodes)||t.nodes.length>128)throw Error('请检查行为树 nodes 数组')
  const selected=node(t,s.sel), pending=s.wire?'选择要连接的子节点，按 Esc 取消':''
  const main=toolbar+`<div id="graph" class="graph dots">
    <div class="canvas-top"><span>${icon('tree',15)}${t.nodes.length} 个节点</span><span>${icon('clock',15)}每 ${esc(t.interval||15)} 帧</span></div>
    <div id="world"></div>
    <div class="float-tools"><div>${btn('minus','minus','','缩小')}<button data-a="fit" id="zoom">100%</button>${btn('plus','plus','','放大')}${rule}${btn('fit','fit','','适应画布   F')}</div>
    <div>${btn('arrange','layout','自动排列','按分支顺序排列节点')}</div></div>
    <div class="canvas-hint ${pending?'placing':''}">${pending||'拖动节点 · 滚轮缩放 · 拖动空白处平移'}</div></div>`
  let props=title('属性',selected?btn('selectRoot','tree','','查看整棵行为树'):icon('tree'))
  if(selected){
    const n=selected,a=nInfo(n),parentNode=parent(t,n.id)
    props+=`<section><div class="identity" style="--tone:${col(a[1])}"><i>${icon(a[2],20)}</i><div><b>${a[0]}</b><small>${esc(n.kind)}</small></div></div><p class="hint">${a[3]}</p>
      ${field('节点标识','id',n.id)}`
    if(own(n,'radius'))props+=num('半径（格）','radius',n.radius,1,128)
    if(own(n,'percent'))props+=num('阈值（%）','percent',n.percent,0,100)
    if(own(n,'frames'))props+=num('时长（帧）','frames',n.frames,1,1000000)
    if(['attackMove','move'].includes(n.kind))props+=field('目的地','point',n.point||'goal',points)
    if(n.kind==='play')props+=field('关联时间轴','name',n.name,vals([...new Set([n.name,...Object.keys(m.data.timelines||{})])]))
    else if(n.name!=null)props+=field('回调名称','name',n.name)
    if(group(n)){
      props+=sub('执行顺序',n.children.length)
      for(const [i,id] of n.children.entries()){
        const sn=node(t,id)
        props+=`<div class="child"><em>${i+1}</em><button data-a="select" ${val(id)} title="${esc(id)}">${esc(sn?nInfo(sn)[0]:id)}</button>
          ${btn('childUp','up','','上移',val(i)+disabled(i===0))}${btn('childDown','down','','下移',val(i)+disabled(i===n.children.length-1))}${btn('detach','disconnect','','断开分支',val(id))}</div>`
      }
      props+=btn('link','plus','连接子节点','可从节点下方的端口拖线',val(n.id),'addChild')
    }
    props+='</section><section>'+buttons(btn('root','tree',t.root===n.id?'根节点':'设为根节点','',disabled(t.root===n.id),'plain'),btn('del','trash','','删除节点',disabled(t.root===n.id),'danger'))
    if(parentNode)props+=`<button data-a="select" ${val(parentNode.id)} class="parent">${icon('up')}父节点 &nbsp; ${esc(parentNode.id)}</button>`
    props+='</section>'
  }else props+=`<section>${field('根节点','root',t.root,vals(t.nodes.map(n=>n.id)))}${num('评估间隔（帧）','interval',t.interval??15,1,3600)}${msg('执行','拖动输出端口到子节点。选中父节点即可调整分支顺序。')}</section>`
  return [left,main,props,`${s.tree}  /  ${t.nodes.length} 个节点`]
}
export function drawGraph(s,t,pos){
  let links='',cards=''
  for(const n of t.nodes){
    const [x,y]=item(pos,n.id)||[0,0]
    const f=nInfo(n),tone=col(f[1])
    if(group(n))n.children.forEach((id,j)=>{
      if(!own(pos,id))return
      const [tx,ty]=pos[id],x1=x+box.w/2,y1=y+box.h+4,x2=tx+box.w/2,y2=ty-5
      const d=Math.max(31,Math.abs(y2-y1)*.55)
      const active=n.id===s.sel||id===s.sel,bg=active?tone:'#506478'
      const l=`M${x1} ${y1} C${x1} ${y1+d} ${x2} ${y2-d} ${x2} ${y2}`
      const mx=(x1+x2)/2,my=(y1+y2)/2
      links+=`<g><path stroke="${bg}" stroke-width="${active?2:1.7}" fill="none" d="${l}"/><g data-a="detach" ${val(id)} class="edge"><title>断开至 ${esc(id)} 的连线</title><circle cx="${mx}" cy="${my}" r="10" stroke="${bg}" fill="#151f29"/><text x="${mx}" y="${my+3.6}" fill="${active?tone:'#a3b8cb'}" text-anchor="middle">${j+1}</text></g></g>`
    })
    const root=t.root===n.id
    cards+=`<div class="node ${on(n.id===s.sel)} ${s.wire===n.id?'source':''}" data-node="${esc(n.id)}" style="--tone:${tone};left:${x}px;top:${y}px;width:${box.w}px;height:${box.h}px" tabindex="0" role="button" aria-label="${esc(n.id)} ${f[0]}">
    ${root?'<span class="root-badge">ROOT</span>':'<i class="port in"></i>'}
    <div><i>${icon(f[2],18)}</i><b>${f[0]}</b></div>
    <div class="node-detail"><small>${esc(n.id)}</small><span>${esc(brief(n))}</span></div>
    ${group(n)?'<i class="port out" title="拖动连接子节点"></i>':''}</div>`
  }
  return `<svg class="links" width="1" height="1" overflow="visible">${links}<path id="guide" fill="none" stroke="#63e9c9" stroke-width="2" stroke-dasharray="5 4"/></svg>${cards}`
}

const tank=`<g stroke-width="1.6" stroke="#0a1720">
  <path d="M-45-31H30L44-20V21L30 32H-45L-53 24V-22Z" fill="#07101ab3" transform="translate(1 5)"/>
  ${[-30,16].map(y=>`<g transform="translate(0 ${y})"><rect x="-47" width="87" height="14" rx="4" fill="#455463"/>${Array.from({length:13},(_,i)=>`<path stroke="#1d2d37" stroke-width="2.5" d="M${i*6.45-43} 1v12"/>`).join('')}</g>`).join('')}
  <path d="M-44-17 -37-23H33L43-12V12L33 23H-37L-44 17Z" fill="#466774"/>
  <path d="M-40-16H31L40-10V10L31 16H-40Z" fill="#7895a0"/>
  <path d="M32-13V13M-34-13V13M-29-13V13M-24-13V13" stroke="#314555" stroke-width="3"/>
  <path d="M-12-17H9L21-9V9L9 17H-12L-18 10V-10Z" fill="#416071"/>
  <path d="M-10-13H8L18-7V7L8 13H-10L-14 8V-8Z" fill="#98b3b4"/>
  <circle cx="-4" cy="-2" r="7" fill="#486574"/><path d="M-8-2H0" stroke="#8ca8b5"/>
  <rect x="20" y="-3" width="48" height="6" fill="#81959e"/><path d="M13-5H34V5H13ZM62-4H72V4H62Z" fill="#415f71"/>
  <path d="M-44-18H-29M-44 18H-29M35-9V-3M35 9V3" stroke="#76e5c1" stroke-width="3"/>
</g>`
const tracks=[['动效','#82b9fd',['anim','voxel','particle']],['闪光','#f5bf6e',['light']],['变换','#b897ee',['scale','rotate','alpha','afterimage']],['事件','#68e0bf',['event']]]
function groupFor(k){return tracks.findIndex(r=>r[2].includes(k.kind))}
export function scene(track,f){
  let scale=1,deg=-19,alpha=1,after=0,overlay='',under=''
  for(const k of track.keys.slice().sort((a,b)=>a.at-b.at)){
    let t=f-k.at
    if(t<0||t>=(k.frames||14))continue
    const elapsed=t/(k.frames||14),z=1-elapsed
    const v=Number(k.from||0)+(Number(k.to||0)-Number(k.from||0))*elapsed
    if(k.kind==='scale'){scale=clamp(v/100,.05,4);continue}
    if(k.kind==='alpha'){alpha=clamp(v/100,0,1);continue}
    if(k.kind==='afterimage'){after=clamp(v/100,0,1);continue}
    if(k.kind==='rotate'){deg+=v;continue}
    let x=k.anchor==='actor'?196:415,y=k.anchor==='actor'?143:97
    if(k.kind==='light')under+=`<circle cx="${x}" cy="${y}" r="${(item({small:72,medium:103,large:136},k.size)||72)*(.7+elapsed)}" opacity="${z}" fill="url(#luma)"/>`
    if(k.kind==='anim'||k.kind==='voxel'||k.kind==='particle'){
      const r=17+elapsed*62
      overlay+=`<g transform="translate(${x} ${y})" opacity="${z}"><circle r="${r}" fill="#ff9d371a" stroke="#fcda87" stroke-width="2"/><circle r="${r*.82}" stroke="#fb982d" fill="url(#luma)"/>`
      for(let i=0;i<17;i++)overlay+=`<path transform="rotate(${i*360/17})" stroke="${i%2?'#ffc977':'#fffbe4'}" stroke-width="${1.4+i%3}" d="M0 ${r*.8}v${(i*7)%27+4}"/>`
      overlay+='</g>'
    }
    if(k.kind==='event')overlay+=`<g transform="translate(${x} ${y})" stroke="#7ff5ce" stroke-dasharray="4 3" fill="none" opacity="${z}"><ellipse rx="${32+74*elapsed}" ry="${17+37*elapsed}"/></g>`
  }
  const pose=`translate(196 143) rotate(${deg}) scale(${scale})`
  return `<svg viewBox="0 0 600 236" width="100%" height="100%" aria-label="时间轴示意">
    <defs><radialGradient id="luma"><stop stop-color="#fffae2" stop-opacity="1"/><stop offset=".3" stop-color="#ffb538" stop-opacity=".84"/><stop offset="1" stop-color="#ff8d18" stop-opacity="0"/></radialGradient><g id="tank">${tank}</g></defs>
    <g stroke="#466672" fill="none"><ellipse cx="196" cy="143" rx="106" ry="58" stroke-dasharray="4 6"/><ellipse cx="196" cy="143" rx="90" ry="46"/>
    <path d="M264 123 393 101" stroke-dasharray="5 4" stroke="#7dddc6"/>
    <g transform="translate(415 97)" stroke="#d4ac72"><ellipse rx="48" ry="25"/><ellipse rx="38" ry="19"/><path d="M-60 0h32M28 0h32M0-34v16M0 18v16"/><circle r="3" fill="#d4ac72"/></g></g>
    <g font-size="11" letter-spacing="2" text-anchor="middle"><text x="196" y="221" fill="#7dddc6">发起单位</text><text x="415" y="48" fill="#efc37c">目标位置</text></g>
    ${under}${after?`<use href="#tank" transform="translate(-39 12) ${pose}" opacity="${after*.32}"/><use href="#tank" transform="translate(-21 6) ${pose}" opacity="${after*.72}"/>`:''}
    <use href="#tank" transform="${pose}" opacity="${alpha}"/>${overlay}</svg>`
}

export function timeline(s,m){
  const defs=m.data.timelines||{},t=item(defs,s.track)
  let left=title('关键帧库',`<small>${Object.keys(keys).length}</small>`)+'<div class="lib">'
  for(const [label,c,kinds] of tracks){
    left+=sub(label)+kinds.map(k=>paletteItem('addKey',k,keys[k][0],keys[k][1],'在当前帧添加'+keys[k][0],c)).join('')
  }
  left+='</div>'
  const top=resourceTools(s,s.track,defs,'时间轴')
  if(!t)return [left,top+empty('创建第一条时间轴','动画、变换和脚本事件可以在同一模拟帧触发。','addDoc'),title('关键帧'),'尚无时间轴']
  if(!Number.isInteger(t.duration)||t.duration<1||t.duration>36000||!Array.isArray(t.keys)||t.keys.length>256)throw Error('请检查时间轴长度和 keys 数组')
  const dur=t.duration,k=t.keys[s.sel]
  const step=[1,2,5,10,15,30,60,120,300,600,1500,3000,6000].find(n=>n*10>=dur)
  let ticks=''
  for(let i=0;i<=dur;i+=step)ticks+=`<i class="tick" style="left:${i*100/dur}%"><small>${i}</small></i>`
  const rows=tracks.map(([label,c,kinds],i)=>{
    const counts=new Map()
    let diamonds=''
    for(let j=0;j<t.keys.length;j++){
      const a=t.keys[j]
      if(!kinds.includes(a.kind))continue
      const order=counts.get(a.at)||0
      counts.set(a.at,order+1)
      const extra=a.frames?`<i class="span" style="left:${a.at/dur*100}%;width:${a.frames/dur*100}%"></i>`:''
      diamonds+=extra+`<button class="diamond ${on(s.sel===j)}" data-key="${j}" style="left:${a.at/dur*100}%;top:${order%3===0?50:order%3===1?22:78}%" title="${esc(a.at)} f · ${kInfo(a)[0]} ${esc(a.name||a.asset||'')}"></button>`
    }
    return `<div class="lane" style="--tone:${c}"><b>${icon(keys[kinds[0]][1],15)}${label}</b><div>${diamonds}</div></div>`
  }).join('')
  const main=top+`<div class="timeline">
    <div class="stage iso"><span class="caption">示意预览</span><span class="capture">15 FPS</span><div id="scene">${scene(t,s.frame)}</div></div>
    <div class="playbar">${btn('stop','stop','','回到开头')}${btn('animate',s.playing?'pause':'play','','预览或暂停   Space','','primary')}${btn('loop','loop','','循环', '',on(s.loop))}
    <input type="number" id="frame" min="0" max="${dur}" value="${s.frame}" aria-label="当前帧"><span>/ &nbsp;${dur} 帧</span><div class="spacer"></div>
    <span>时长</span><input type="number" data-f="duration" min="1" max="36000" value="${dur}" aria-label="时间轴长度"><span>帧</span></div>
    <div class="sequencer"><div id="ruler">${ticks}<div id="needle" style="left:${100*s.frame/dur}%"></div></div>${rows}</div>
    </div>`
  let props=title('关键帧',`<small>${t.keys.length}</small>`)
  if(k){
    const info=kInfo(k)
    props+=`<section><div class="identity" style="--tone:${tracks[groupFor(k)]?.[1]}"><i>${icon(info[1],20)}</i><div><b>${info[0]}</b><small>${esc(k.kind)}</small></div></div>
    ${num('触发帧','at',k.at,0,dur-(k.frames||0))}
    ${field('锚点','anchor',k.anchor||'cell',k.frames?{actor:'发起单位',target:'目标单位'}:{cell:'固定位置',actor:'发起单位',target:'目标单位'})}`
    if(k.asset!=null)props+=field('资源标识','asset',k.asset)
    if(k.kind==='event')props+=field('事件名称','name',k.name)+num('数值','value',k.value??0)
    if(k.size!=null)props+=field('闪光大小','size',k.size,{small:'小',medium:'中',large:'大'})
    if(k.frames){
      const unit=k.kind==='rotate'?'°':'%',lo=k.kind==='scale'?1:k.kind==='rotate'?-36000:0,hi=k.kind==='scale'?400:k.kind==='rotate'?36000:100
      const from=num('起始 '+unit,'from',k.from,lo,hi)
      props+=num('持续帧数','frames',k.frames,1,Math.min(3600,dur-k.at))+(k.to!=null?pair(from,num('结束 '+unit,'to',k.to,lo,hi)):from)
    }
    props+=buttons(btn('duplicate','copy','复制','','','plain'),btn('del','trash','删除','','','danger'))+'</section>'
  }
  props+='<section>'+sub('执行列表')+t.keys.map((k,i)=>[i,k]).sort((a,b)=>a[1].at-b[1].at).map(([i,k])=>`<button class="item ${on(i===s.sel)}" data-a="key" ${val(i)}><em>${esc(k.at)}</em>${icon(kInfo(k)[1],15)}<span>${esc(k.asset||k.name||kInfo(k)[0])}</span></button>`).join('')+'</section>'
  return [left,main,props,`${s.track}  /  ${t.keys.length} 个关键帧`]
}

const samples={frame:73,'house.hero':503,'house.respawn':0,'house.canCharge':1,'house.canFire':1,'house.canRepair':1,selection:1,health:341,strength:400,'global.wave':2,'global.threat':4,'global.goal':12,'house.teamScore':5,'global.station':620,'global.maxStation':800,'house.pilotHP':640,'house.maxPilotHP':800,'house.shield':87,'house.resource.energy':66,'house.limit.energy':100,'unit.attr.power':280}
export const hudBackdrop=`<svg viewBox="0 0 1096 720" width="100%" height="100%" preserveAspectRatio="xMidYMid slice">
    <path d="M0 40 1096 588M0 649 1096 101" stroke="#10212e" stroke-width="115"/>
    <path d="M0 40 1096 588M0 649 1096 101" stroke="#325264" stroke-width="2" stroke-dasharray="15 15"/>
    <g fill="#284457" stroke="#49687a" opacity=".8">
    ${[[710,465,80],[892,537,50],[650,553,55],[358,215,44],[260,170,77],[485,132,110]].map(([x,y,h])=>`<g transform="translate(${x} ${y})"><path d="M-55 0l55 28 55-28v-${h}l-55-28-55 28z"/><path fill="#355568" d="M-55-${h}l55-28 55 28-55 28z"/><path fill="#1d3445" d="M0 28l55-28v-${h}L0 ${28-h}z"/></g>`).join('')}</g>
    <ellipse cx="548" cy="362" rx="92" ry="50" stroke="#5ec7b1" stroke-dasharray="8 5" fill="none"/>
    <g transform="translate(548 360) rotate(-24)">${tank}</g></svg>`

const waiting={...samples,selection:0,'house.hero':0,'house.respawn':125,'house.pilotHP':0,'house.shield':0,
  'unit.attr.power':0,'house.canCharge':0,'house.canFire':0}
const sampleData=s=>s.waiting?waiting:samples
export function visibleWidget(w,i,s){
  if(i===s.sel)return true
  if(w.hidden&&!s.show)return false
  if(w.kind==='world'&&s.waiting)return false
  // Keep unrecognized bindings editable. No simulation code runs here.
  return !w.show_if||item(sampleData(s),w.show_if)!==0
}
export function editWidgets(layout,s){
  const options={...s,waiting:layout[s.sel]?.show_if==='house.respawn'}
  return layout.map((w,i)=>visibleWidget(w,i,options)?drawWidget(w,i,options):'').join('')
}
export function drawWidget(w,i,s,box=rect(w)){
  const [x,y,width,height]=box,data=sampleData(s)
  const disabled=w.disabled||(w.enable_if&&item(data,w.enable_if)===0)
  const kind=w.kind||'label',v=item(data,w.bind)??w.value??(kind==='cooldown'?58:0)
  const max=item(data,w.maximum)??w.max??100,text=esc(String(w.text||'').replaceAll('{value}',v).replaceAll('{max}',max).replaceAll('{unit}',503).replaceAll('{frame}',samples.frame).replaceAll('{remaining}',Math.max(0,v-samples.frame)))
  const fill=clamp(v/Math.max(max,1)*100,0,100)
  const bg=w.background?color(w.background):['button','panel','grid','list','cooldown','bar'].includes(kind)?'#14232fee':'transparent'
  const fg=color(w.color||'#e1eded')
  const cols=kind==='grid'?clamp(w.columns||1,1,12):1,rows=clamp(w.rows||1,1,16)
  const content=['bar','cooldown'].includes(kind)?`<i style="width:${fill}%"></i>`:
    ['grid','list'].includes(kind)?`<div style="grid-template-columns:repeat(${cols},1fr);grid-template-rows:repeat(${rows},1fr)">${(w.items||[]).slice(0,cols*rows).map(l=>`<span>${esc(l)}</span>`).join('')}</div>`:
    kind==='image'?icon('image',26):text
  return `<div data-widget="${i}" title="${esc(w.id)}" class="widget wd-${esc(kind)} ${on(s.sel===i)} ${w.hidden||disabled?'ghosted':''}" style="left:${x}px;top:${y}px;width:${width}px;height:${height}px;color:${fg};background:${bg}"><div class="widget-body">${content}</div>${s.sel===i?'<i class="resize"></i>':''}</div>`
}
export function ui(s,m){
  const layout=m.layout,w=layout[s.sel]
  if(layout.length>128)throw Error('每个插件最多可以显示 128 个控件')
  const left=title('控件库',`<small>9</small>`)+`<div class="wlib">${Object.entries(widgets).map(([k,[name,ic]])=>btn('addWidget',ic,name,'添加'+name,val(k)+' draggable="true"')).join('')}</div>
  ${title('图层',`<small>${layout.length}</small>`)}
  <div class="lib layers">${layout.map((w,i)=>`<div class="layer ${on(s.sel===i)}"><button data-a="widget" ${val(i)}>${icon(wInfo(w)[1],15)}<span>${esc(w.id)}</span></button>
    ${btn('hide','eye','',w.hidden?'显示':'隐藏',val(i),w.hidden?'off':'')}</div>`).reverse().join('')}</div>`
  const main=toolbar(s,'界面布局','<small>1096 × 720</small>',btn('previewHUD','expand','多尺寸','按窗口、侧栏和底栏尺寸预览','','tight')+btn('snap','grid','吸附','4 像素网格','',on(s.snap))+btn('hideAll','eye','隐藏层','显示隐藏控件','',on(s.show)))+
  `<div class="artboard dots"><div id="hudBox"><div id="hud" class="iso">
    ${hudBackdrop}
    ${editWidgets(layout,s)}</div></div>
    <div class="canvas-hint">拖动移动 · 右下角缩放 · 数据为示意值</div></div>`
  let props=title('控件属性',w?`<small>${wInfo(w)[0]}</small>`:'')
  if(!w)props+=msg('选择控件','点击左侧图层或画面。越靠上的图层越靠前。')
  else {
    const bound=(l,f)=>field(l,f,w[f]||'','text','list="bindings"')
    props+=`<section>${field('控件标识','id',w.id)}
    ${w.kind!=='world'?field('锚点','anchor',w.anchor||'top-left',anchors):''}
    ${pair(num('X','x',w.x??0,-4096,4096),num('Y','y',w.y??0,-4096,4096))}
    ${pair(num('宽度','w',w.w,1,4096),num('高度','h',w.h,1,4096))}
    ${buttons(btn('raise','up','上移','图层前移',disabled(s.sel===layout.length-1)),btn('lower','down','下移','图层后移',disabled(s.sel===0)),btn('duplicate','copy','','复制控件'),btn('del','trash','','删除控件','','danger'))}</section><section>${sub('内容与样式')}`
    if(w.kind==='image')props+=field('图片文件','image',w.image)
    if(!['panel','bar','cooldown','image'].includes(w.kind))props+=field('文本','text',w.text)
    if(['list','grid'].includes(w.kind)){
      props+=pair(num('列数','columns',w.columns||1,1,12),num('行数','rows',w.rows||1,1,16))+field('项目（每行一项）','items',(w.items||[]).join('\n'),'textarea')
    }
    props+=field('悬停提示','tooltip',w.tooltip)+pair(field('前景色','color',w.color),field('背景色','background',w.background))+
      num('脉冲半周期（毫秒）','pulse',w.pulse||0,0,100000)+'</section><section>'+sub('数据绑定')+
      bound('当前值','bind')+bound('最大值','maximum')+pair(num('初始值','value',w.value||0),num('上限','max',w.max||0))+
      bound('显示条件','show_if')+bound('可用条件','enable_if')+
      `<datalist id="bindings">${[...new Set([...Object.keys(samples),...layout.flatMap(q=>[q.bind,q.maximum,q.enable_if,q.show_if])])].filter(Boolean).map(v=>`<option value="${esc(v)}"></option>`).join('')}</datalist>`+
      '</section><section>'+sub('交互')+field('同步指令','command',w.command)+pair(num('参数','arg',w.arg||0),field('快捷键','hotkey',w.hotkey,'text','maxlength="1"'))+
      field('拖放指令','drop',w.drop)+[['hidden','初始隐藏'],['disabled','禁用'],['drag','启用拖动'],['pass_through','鼠标穿透']].map(([k,l])=>field(l,k,w[k],'checkbox')).join('')+'</section>'
  }
  return [left,main,props,'控件 '+layout.length+' / 128']
}

const modes={
  victory:{engine:'引擎结算',score:'队伍积分',survive:'生存计时',lastTeam:'最后存活队伍',script:'脚本决定'},
  vision:{map:'沿用地图',fog:'战争迷雾',shroud:'黑幕探索',revealed:'全图可见'},
  scope:{unit:'单位',house:'玩家',global:'全局'}
}
const toggles=[
  ['baseBuilding','基地建设',true],['production','生产单位',true],['harvest','采集资源',true],
  ['autoJoin','玩家自动加入',true],['cooperative','玩家合作',false],['heroOnly','仅控制英雄',false],['followCamera','镜头跟随',false]
]
export function mode(s,m){
  const d=m.data,config=d.mode,slug=s.section
  const sections={mode:'对局规则',resources:'资源系统',attributes:'自定义属性'}
  const left=title('模式设置')+`<div class="lib">${Object.entries(sections).map(([k,v],i)=>btn('section',['mode','cube','bar'][i],v,v,val(k),'item '+on(slug===k))).join('')}</div>`
  const main=toolbar(s,sections[slug],'<small>game.json</small>',slug==='mode'?
    (config?btn('dropMode','trash','移除模式','','','danger'):''):btn('newDef','plus','添加','添加定义','','plain'))
  const entries=Object.entries(d[slug]||{})
  let content='',props=title('配置说明')
  if(slug==='mode'){
    if(config){
      const v=config.victory||'engine'
      content+=panel('胜负目标','01')+'<div class="form">'+
        pair(field('模式标识','id',config.id),field('胜负条件','victory',v,modes.victory))+
        pair(v==='score'?num('目标分数','scoreLimit',config.scoreLimit,1,1000000000):
          v==='survive'?num('存活帧数','duration',config.duration,1,100000000):
          field('结算方式','_',modes.victory[v],'text','disabled'),num('英雄复活帧数','respawnFrames',config.respawnFrames??0,0,1000000))+'</div>'
      content+=panel('视野与控制','02')+'<div class="form">'+
        pair(field('视野模式','vision',config.vision||'map',modes.vision),field('共享视野','sharedVision',config.sharedVision??'auto',{auto:'沿用地图',true:'开启',false:'关闭'}))+
        `<div class="toggleGrid">${toggles.map(([k,l,b])=>field(l,k,config[k]??b,'checkbox')).join('')}</div></div>`
      props+=msg('唯一模式','一个模组中只允许一个插件声明模式。其他插件可以提供技能、属性或自定义资源。')+
        msg('帧数','计时使用模拟帧。复活帧数为 0 时不自动复活。')+msg('控制范围','开启仅控制英雄前，请先在脚本中用 Mode.hero 绑定单位。')
    }else content=empty('此插件未声明对局模式','所有插件共享一组模式规则。','newMode')
  }else{
    const resource=slug==='resources'
    content=entries.map(([id,o],i)=>{
      const b=`def/${i}/`
      return `<div class="def">${panel(id,String(i+1).padStart(2,'0'),btn('dropDef','trash','','移除 '+id,val(id),'danger'))}<div class="form">
        ${pair(field('标识',b+'key',id),resource?num('收入',b+'income',o.income||0):field('作用域',b+'scope',o.scope||'unit',modes.scope))}
        ${pair(num('初始值',b+'initial',o.initial??o.min??0),num('上限',b+'max',o.max??(resource?1000000:100)))}
        ${resource?'':pair(num('下限',b+'min',o.min??0),num('恢复值',b+'regen',o.regen??0))}
        ${num('结算周期（帧）',b+'period',o.period??15,1,1000000)}</div></div>`
    }).join('')||empty('添加'+sections[slug],'定义数据后，可以在规则脚本和界面中引用。','newDef')
    props+=resource?msg('资源','每位玩家有自己的余额。Resources.pay 会同时检查所有费用，余额不足时不扣款。')+msg('界面绑定','用 house.resource.energy 和 house.limit.energy 显示当前值和上限。'):
      msg('属性','先叠加固定值，再应用百分比，最后加修正值并限制在上下限之间。')+msg('百分比','百分比按万分之一计算，1500 代表增加 15%。')
    props+=msg('改名','请同步修改引用此标识的脚本与控件。')
  }
  return [left,main+'<div class="scroll"><div class="forms">'+content+'</div></div>',props,sections[slug]]
}
export const roles=p=>Object.keys(codeNames).filter(k=>k==='manifest'||own(p.sources,k))
export function code(s,p){
  const files=roles(p),k=s.role,name=p.names[k]||'plugin.toml',src=k==='manifest'?p.manifest:p.sources[k]||''
  const left=title('项目文件')+`<div class="lib">${files.map(r=>btn('role','file',p.names[r]||'plugin.toml',codeNames[r],val(r),'item '+on(k===r))).join('')}</div>`
  const main=toolbar(s,codeNames[k],`<small>${esc(name)}</small>`,['layout','data'].includes(k)?btn('format','list','格式化','格式化 JSON'):'')+
    `<div class="code"><pre id="lines" aria-hidden="true"></pre><textarea id="source" wrap="off" spellcheck="false" aria-label="${esc(name)}" ${k==='manifest'?'readonly':''}></textarea></div>`
  let info=title('文件信息')+`<section><div class="fileid">${icon('folder')}<span>Plugins / ${esc(p.folder)}<br>${esc(name)}</span></div>
    <p class="hint">${esc(({manifest:'清单只读。修改清单后请重新打开项目。',data:'模式、资源、行为树和时间轴使用同一份数据。',layout:'每个控件都有独立的标识，数组末尾的控件显示在最上层。',simulation:'模拟逻辑参与联机校验。发送指令时请在命令处理函数中核算费用。',presentation:'界面在本地虚拟机运行，交互产生的指令由模拟端验证。'})[k])}</p></section>`
  if(k!=='manifest')info+=msg('快捷键','Ctrl+S 保存，Ctrl+Enter 校验。按 Tab 插入两个空格。')+msg('对局中重载','单机中按 F12 打开调试面板，F6 刷新界面，F5 重新验证规则。')
  return [left,main,info,`${name} / UTF-8`,src]
}
