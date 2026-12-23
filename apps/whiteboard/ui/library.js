// Library: reusable sets and whole boards kept on disk under data/library. Save the selected set (or the whole
// board), drag an entry onto the board to insert it, export it to a .vwset.json file, import one back.
import {createPanel} from './panel.js';

export function init(board){
  const panel=createPanel({id:'library',title:'Library',width:318,place:v=>{
    // Bottom-right, but never on top of the set tree stacked above it.
    const tree=document.getElementById('settree')?.getBoundingClientRect();
    const y=Math.max(v.h-(v.h*.24+120)-44,tree&&tree.right>v.w-340?tree.bottom+10:0);
    return {x:v.w-318-22,y};
  }});
  panel.body.innerHTML='<div class="bar"><button class="save-set" title="Save the selected set">Save set</button><button class="save-board" title="Save the whole board">Save board</button><button class="import" title="Import a .vwset.json file">Import…</button><input type="file" accept=".json,application/json" hidden></div><div class="grid"></div>';
  const grid=panel.body.querySelector('.grid'),file=panel.body.querySelector('input[type=file]');
  const saveSet=panel.body.querySelector('.save-set');

  const selectedSet=()=>[...board.selected].find(id=>board.objects.get(id)?.type==='set')||null;
  const refreshButtons=()=>{saveSet.disabled=!selectedSet();saveSet.title=selectedSet()?'Save the selected set':'Select a set first';};

  function ask(caption,initial){
    return new Promise(resolve=>board.openEditor({at:null,heading:caption,caption,initial:{text:initial},
      onSubmit:v=>{resolve(v.text.trim());},onCancel:()=>resolve(null)}));
  }
  async function save(target){
    const set=target!=='board'?board.objects.get(target):null;
    const title=await ask('Library title',set?.title||'Whole board');
    if(!title)return;
    await board.send({op:'library',save:target,title}).catch(()=>{});
  }
  saveSet.onclick=()=>{const s=selectedSet();if(s)save(s);};
  panel.body.querySelector('.save-board').onclick=()=>save('board');
  panel.body.querySelector('.import').onclick=()=>file.click();
  file.onchange=async()=>{
    const f=file.files[0];file.value='';if(!f)return;
    try{
      const entry=JSON.parse(await f.text());
      if(entry.format!=='vwset')throw Error('not a vwset file');
      await board.send({op:'library',import:entry});
    }catch(e){board.notify('Import failed: '+e.message);}
  };

  function render(){
    refreshButtons();
    if(!board.library.length){grid.replaceChildren(Object.assign(document.createElement('div'),{className:'empty',textContent:'Nothing saved yet. Select a set and press Save set.'}));return;}
    grid.replaceChildren(...board.library.map(e=>{
      const el=document.createElement('div');el.className='entry';el.dataset.id=e.id;el.title=`${e.title} · ${e.count} objects`;
      el.innerHTML='<img alt="" draggable="false"><div class="cap"></div><div class="acts"><button class="exp" title="Export to a file">⇩</button><button class="ren" title="Rename">✎</button><button class="del" title="Delete">×</button></div>';
      el.querySelector('img').src=`/library/${encodeURIComponent(e.id)}/preview.svg?${Math.floor(e.created)}`;
      el.querySelector('.cap').textContent=e.title+(e.kind==='board'?' (board)':'');
      el.querySelector('.exp').onclick=ev=>{ev.stopPropagation();const a=document.createElement('a');a.href='/library/'+encodeURIComponent(e.id);a.download=e.title.replace(/[^\w.-]+/g,'-')+'.vwset.json';document.body.append(a);a.click();a.remove();};
      el.querySelector('.ren').onclick=async ev=>{ev.stopPropagation();const t=await ask('Rename entry',e.title);if(t)board.send({op:'library',rename:e.id,title:t}).catch(()=>{});};
      el.querySelector('.del').onclick=ev=>{ev.stopPropagation();board.send({op:'library',delete:e.id}).catch(()=>{});};
      el.ondblclick=()=>insert(e.id,board.worldCenter());
      el.onpointerdown=ev=>{if(ev.button===0&&!ev.target.closest('.acts'))startDrag(ev,e,el);};
      return el;
    }));
  }
  async function insert(id,at,into){
    const result=await board.send({op:'library',insert:id,at:[Math.round(at.x),Math.round(at.y)],...(into?{into}:{})}).catch(()=>null);
    if(result?.warnings?.length)board.notify(result.warnings.join(' · '));
    if(result?.inserted?.length)board.select(result.inserted.filter(i=>board.objects.get(i)?.type==='set').slice(0,1).concat(result.inserted.filter(i=>board.objects.get(i)?.type!=='set').slice(0,50)));
  }
  // A pointer-driven drag (no native drag-and-drop, so no browser ghost image or text selection).
  function startDrag(ev,entry,el){
    const sx=ev.clientX,sy=ev.clientY;let ghost=null;
    el.setPointerCapture(ev.pointerId);
    const move=m=>{
      if(!ghost&&Math.hypot(m.clientX-sx,m.clientY-sy)>6){
        ghost=document.createElement('div');ghost.id='library-ghost';
        const img=document.createElement('img');img.src=el.querySelector('img').src;ghost.append(img);document.body.append(ghost);
      }
      if(ghost){ghost.style.left=(m.clientX-60)+'px';ghost.style.top=(m.clientY-40)+'px';}
    };
    const up=m=>{
      el.removeEventListener('pointermove',move);el.removeEventListener('pointerup',up);el.removeEventListener('pointercancel',up);
      ghost?.remove();
      if(!ghost)return;
      const target=document.elementFromPoint(m.clientX,m.clientY);
      if(target?.closest('.panel,header,#guide'))return;
      const at=board.toWorld(m.clientX,m.clientY),into=board.setAt(at);
      insert(entry.id,at,into);
    };
    el.addEventListener('pointermove',move);el.addEventListener('pointerup',up);el.addEventListener('pointercancel',up);
  }
  for(const n of ['library','snapshot'])board.on(n,render);
  board.on('selection',refreshButtons);
  render();
}
