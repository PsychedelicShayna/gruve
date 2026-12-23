// Small floating dialogs: the text editor beside an object, the set title+colour dialog, the mark note box.
const $=id=>document.getElementById(id);

export function init(board){
  const form=$('editor'),titleInput=$('title'),textInput=$('text');
  let current=null;

  function place(box){
    const a=box?board.toScreen(box.x,box.y):{x:innerWidth/2-150,y:innerHeight/3},b=box?board.toScreen(box.x+box.w,box.y+box.h):a;
    const width=300,height=form.offsetHeight||220;
    let y=b.y+10;
    if(y+height>innerHeight-50)y=Math.max(70,a.y-height-10);
    form.style.left=Math.max(10,Math.min(innerWidth-width-10,a.x))+'px';
    form.style.top=Math.max(70,Math.min(innerHeight-height-50,y))+'px';
  }
  function closeEditor(){
    if(!current)return;
    form.hidden=true;document.removeEventListener('pointerdown',outside,true);
    const c=current;current=null;c.onCancel?.();
  }
  async function submit(){
    if(!current)return;
    const c=current,values={title:titleInput.value,text:textInput.value};
    try{await c.onSubmit?.(values);}catch{return;}   // a refusal keeps the editor open, so the typed text is never lost
    if(current!==c)return;
    current=null;form.hidden=true;document.removeEventListener('pointerdown',outside,true);
  }
  function outside(e){
    if(form.contains(e.target))return;
    const changed=current&&(textInput.value!==current.initial.text||titleInput.value!==current.initial.title);
    if(changed)submit();else closeEditor();
  }
  board.closeEditor=closeEditor;
  board.openEditor=opts=>{
    if(current)closeEditor();
    const initial={title:opts.initial?.title||'',text:opts.initial?.text||''};
    current={...opts,initial};
    $('title-label').hidden=!opts.title;
    $('text-caption').textContent=opts.caption||'Text';
    form.querySelector('.hint').textContent=opts.multiline?'Ctrl-Enter saves · Enter newline · Esc cancels':'Enter saves · Shift-Enter newline · Esc cancels';
    titleInput.value=initial.title;textInput.value=initial.text;
    form.hidden=false;place(opts.at);
    setTimeout(()=>document.addEventListener('pointerdown',outside,true),0);
    const field=opts.title?titleInput:textInput;
    field.focus();if(opts.atEnd||!opts.title)field.setSelectionRange?.(field.value.length,field.value.length);
  };
  form.onsubmit=e=>{e.preventDefault();submit();};
  form.onkeydown=e=>{
    e.stopPropagation();
    if(e.key==='Escape'){e.preventDefault();closeEditor();return;}
    if(e.key!=='Enter')return;
    const multiline=current?.multiline;
    if(e.target===titleInput){e.preventDefault();(multiline||current?.title)&&textInput.focus();return;}
    if(multiline?(e.ctrlKey||e.metaKey):!e.shiftKey){e.preventDefault();submit();}
  };

  // ---- set dialog ----
  board.openSetDialog=({heading='New set',title='',color='#7ab8ff',ok='Create'}={})=>new Promise(resolve=>{
    const overlay=document.createElement('div');overlay.id='set-dialog';
    overlay.innerHTML=`<form><h3></h3><label>Title<input name="title" autocomplete="off" placeholder="Name this set"></label><div class="swatches"></div><div class="preview"></div><div class="row"><button type="button" class="cancel">Cancel</button><button class="primary">${ok}</button></div></form>`;
    const f=overlay.querySelector('form'),input=f.elements.title,sw=overlay.querySelector('.swatches'),preview=overlay.querySelector('.preview');
    overlay.querySelector('h3').textContent=heading;input.value=title;
    let chosen=color;
    const custom=document.createElement('input');custom.type='color';custom.value=/^#[0-9a-f]{6}$/i.test(color)?color:'#7ab8ff';custom.title='Custom colour';
    const paint=()=>{
      preview.style.borderColor=chosen;preview.style.background=chosen+'22';preview.style.color='#eef4ff';preview.textContent=input.value||'Set';
      for(const b of sw.querySelectorAll('.swatch'))b.classList.toggle('on',b.dataset.color===chosen);
    };
    for(const c of board.SET_COLORS){
      const b=document.createElement('button');b.type='button';b.className='swatch';b.dataset.color=c;b.style.background=c;b.title=c;
      b.onclick=()=>{chosen=c;custom.value=c;paint();};sw.append(b);
    }
    custom.oninput=()=>{chosen=custom.value;paint();};sw.append(custom);
    const done=v=>{overlay.remove();removeEventListener('keydown',esc,true);resolve(v);};
    const esc=e=>{if(e.key==='Escape'){e.stopPropagation();done(null);}};
    addEventListener('keydown',esc,true);
    f.onsubmit=e=>{e.preventDefault();done({title:input.value.trim(),color:chosen});};
    f.onkeydown=e=>e.stopPropagation();
    overlay.querySelector('.cancel').onclick=()=>done(null);
    overlay.onpointerdown=e=>{if(e.target===overlay)done(null);};
    input.oninput=paint;
    document.body.append(overlay);paint();input.focus();input.select();
  });

  // ---- mark note ----
  const noteInput=$('mark-note');let noteMark=null;
  function placeNote(){
    if(noteInput.hidden||!noteMark)return;
    const m=board.marks.find(x=>x.id===noteMark.id)||noteMark,p=board.markPosition(m),s=board.toScreen(p.x,p.y);
    noteInput.style.left=(s.x+20)+'px';noteInput.style.top=(s.y-14)+'px';
  }
  async function commitNote(){
    const mark=noteMark;if(!mark)return;
    const note=noteInput.value.trim();noteMark=null;noteInput.hidden=true;
    if(note!==(mark.note||''))await board.post('/marks',{update:{id:mark.id},note}).catch(()=>{});
  }
  board.editMarkNote=mark=>{
    if(noteMark)commitNote();
    noteMark=mark;noteInput.value=mark.note||'';noteInput.hidden=false;placeNote();noteInput.focus();noteInput.select();
  };
  noteInput.onkeydown=e=>{
    e.stopPropagation();
    if(e.key==='Enter'){e.preventDefault();commitNote();}
    if(e.key==='Escape'){e.preventDefault();noteMark=null;noteInput.hidden=true;}
  };
  noteInput.onblur=()=>{if(noteMark)commitNote();};
  board.on('view',placeNote);
}
