// Set tree: sets and what is in them, a by-type view, and the marks. Objects that belong to no set stay hidden
// unless asked for. Click a row to select it and fly the camera there.
import {createPanel} from './panel.js';
import {setIndex} from '/engine.js';

const LIMIT=200;
const clip=(s,n=42)=>{s=String(s??'').replace(/\s+/g,' ').trim();return s.length>n?s.slice(0,n-1)+'…':s;};

export function init(board){
  const panel=createPanel({id:'settree',title:'Set tree',width:290,place:v=>({x:v.w-290-22,y:260})});
  panel.body.innerHTML='<div class="tabs"><button data-view="sets">Sets</button><button data-view="types">By type</button><label title="Show objects that belong to no set"><input type="checkbox" class="loose"> loose</label></div><div class="tree"></div>';
  const tree=panel.body.querySelector('.tree'),loose=panel.body.querySelector('.loose');
  let view=localStorage.getItem('vwb-tree-view')||'sets',showLoose=localStorage.getItem('vwb-tree-loose')==='1';
  const open=new Set(JSON.parse(localStorage.getItem('vwb-tree-open')||'[]'));
  loose.checked=showLoose;
  const persistOpen=()=>localStorage.setItem('vwb-tree-open',JSON.stringify([...open].slice(-400)));

  const kindOf=o=>o.preset||o.type;
  function nameOf(o){
    const p=o.params||{};
    if(o.type==='set')return o.title||'Untitled set';
    if(o.preset==='table')return 'table '+(p.rows?.length||0)+'×'+(p.cols||'?');
    if(o.preset==='list')return p.title||(p.items||[]).join(', ')||o.id;
    const t=p.title||p.text||o.title||o.text||o.label;
    return t?clip(t):o.id;
  }
  const isRoot=o=>o.parent===undefined||o.parent===null;

  function go(id){
    const o=board.objects.get(id);if(!o)return;
    board.select([id]);
    const b=board.boxOfId(id);if(b)board.centerOn(b);
  }
  function row(depth,{twist,dot,label,meta,sel,onclick,ontwist,remove}){
    const r=document.createElement('div');r.className='node'+(sel?' sel':'');r.style.paddingLeft=(6+depth*14)+'px';
    const t=document.createElement('span');t.className='twist';t.textContent=twist||'';
    if(twist&&ontwist)t.onclick=e=>{e.stopPropagation();ontwist();};
    r.append(t);
    if(dot){const d=document.createElement('span');d.className='dot';d.style.background=dot;r.append(d);}
    const n=document.createElement('span');n.className='name';n.textContent=label;n.title=label;r.append(n);
    if(meta){const m=document.createElement('span');m.className='meta';m.textContent=meta;r.append(m);}
    if(remove){const x=document.createElement('button');x.className='x';x.textContent='×';x.title='Delete';x.onclick=e=>{e.stopPropagation();remove();};r.append(x);}
    r.onclick=onclick;return r;
  }
  const section=(text,count)=>{const s=document.createElement('div');s.className='section';s.textContent=count!==undefined?`${text} · ${count}`:text;return s;};

  function setNode(out,id,depth,index,seen){
    const s=board.objects.get(id);if(!s||seen.has(id))return;seen.add(id);
    const members=(s.members||[]).filter(m=>board.objects.has(m));
    const kids=members.filter(m=>board.objects.get(m).type==='set'),items=members.filter(m=>!['set','edge'].includes(board.objects.get(m).type));
    const expandable=kids.length||items.length,isOpen=open.has(id);
    out.push(row(depth,{twist:expandable?(isOpen?'▾':'▸'):'',ontwist:()=>{isOpen?open.delete(id):open.add(id);persistOpen();rebuild();},
      dot:s.color||'#7ab8ff',label:nameOf(s),meta:String(items.length+kids.length),sel:board.selected.has(id),onclick:()=>go(id),
      remove:()=>board.send({op:'remove',select:id,duration:150}).catch(()=>{})}));
    if(!isOpen)return;
    for(const k of kids)setNode(out,k,depth+1,index,seen);
    for(const m of items.slice(0,LIMIT)){
      const o=board.objects.get(m);
      out.push(row(depth+1,{dot:o.color||o.fill||null,label:nameOf(o),meta:kindOf(o),sel:board.selected.has(m),onclick:()=>go(m)}));
    }
    if(items.length>LIMIT){const e=document.createElement('div');e.className='empty';e.style.paddingLeft=(20+depth*14)+'px';e.textContent=`… ${items.length-LIMIT} more`;out.push(e);}
  }
  function buildSets(out){
    const index=setIndex(board.objects),seen=new Set();
    const roots=[...board.objects.values()].filter(o=>o.type==='set'&&!index.has(o.id));
    if(!roots.length)out.push(Object.assign(document.createElement('div'),{className:'empty',textContent:'No sets yet. Select objects and press Ctrl-G.'}));
    for(const s of roots)setNode(out,s.id,0,index,seen);
    if(showLoose){
      const index2=index,free=[...board.objects.values()].filter(o=>isRoot(o)&&!['set','edge'].includes(o.type)&&!index2.has(o.id));
      out.push(section('Not in a set',free.length));
      for(const o of free.slice(0,LIMIT))out.push(row(0,{dot:o.color||o.fill||null,label:nameOf(o),meta:kindOf(o),sel:board.selected.has(o.id),onclick:()=>go(o.id)}));
      if(free.length>LIMIT)out.push(Object.assign(document.createElement('div'),{className:'empty',textContent:`… ${free.length-LIMIT} more`}));
    }
  }
  function buildTypes(out){
    const groups=new Map();
    for(const o of board.objects.values()){
      if(!isRoot(o))continue;
      const k=o.type==='edge'?'edge':kindOf(o);
      if(!groups.has(k))groups.set(k,[]);groups.get(k).push(o);
    }
    for(const [k,list] of [...groups].sort((a,b)=>b[1].length-a[1].length)){
      const key='type:'+k,isOpen=open.has(key);
      out.push(row(0,{twist:isOpen?'▾':'▸',ontwist:()=>{isOpen?open.delete(key):open.add(key);persistOpen();rebuild();},label:k,meta:String(list.length),onclick:()=>{isOpen?open.delete(key):open.add(key);persistOpen();rebuild();}}));
      if(isOpen)for(const o of list.slice(0,LIMIT))out.push(row(1,{dot:o.color||o.fill||null,label:nameOf(o),sel:board.selected.has(o.id),onclick:()=>go(o.id)}));
      if(isOpen&&list.length>LIMIT)out.push(Object.assign(document.createElement('div'),{className:'empty',textContent:`… ${list.length-LIMIT} more`}));
    }
  }
  function buildMarks(out){
    const marks=board.marks;
    out.push(section('Marks',marks.length));
    if(!marks.length)out.push(Object.assign(document.createElement('div'),{className:'empty',textContent:'None. The Mark tool (M) leaves numbered pointers for the model.'}));
    for(const m of marks){
      out.push(row(0,{dot:m.read?'#6f8099':'#6ee7a0',label:`${m.n}. ${m.note||'(no note)'}`,meta:m.read?'read':'new',sel:board.selectedMarks.has(m.id),
        onclick:()=>{board.selectMarks([m.id]);const p=board.markPosition(m);board.centerOn({x:p.x,y:p.y,w:0,h:0});},
        remove:()=>board.post('/marks',{delete:m.id}).catch(()=>{})}));
    }
  }
  function rebuild(){
    for(const b of panel.body.querySelectorAll('.tabs button'))b.classList.toggle('active',b.dataset.view===view);
    const out=[];
    (view==='sets'?buildSets:buildTypes)(out);
    buildMarks(out);
    tree.replaceChildren(...out);
  }
  panel.body.querySelectorAll('.tabs button').forEach(b=>b.onclick=()=>{view=b.dataset.view;localStorage.setItem('vwb-tree-view',view);rebuild();});
  loose.onchange=()=>{showLoose=loose.checked;localStorage.setItem('vwb-tree-loose',showLoose?'1':'0');rebuild();};
  let timer=null;
  const later=()=>{if(panel.state.collapsed)return;clearTimeout(timer);timer=setTimeout(rebuild,200);};
  for(const n of ['snapshot','render','marks','selection'])board.on(n,later);
  rebuild();
  board.settree={rebuild,open};
}
