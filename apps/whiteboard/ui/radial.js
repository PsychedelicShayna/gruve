// Right-click radial menu. Inner ring: interaction tools. Outer ring: creation tools (the surface the agent also
// drives). Left-click picks a tool; right-click a tool for its properties.

const INNER=84,OUTER=156,SIZE=48;

export function init(board){
  let root=null,props=null;

  function close(){props?.remove();props=null;root?.remove();root=null;removeEventListener('keydown',onKey,true);}
  function onKey(e){if(e.key==='Escape'){e.stopPropagation();if(props){props.remove();props=null;}else close();}}

  function ringItems(zone){
    return [...board.tools.values()].filter(t=>t.constructor.zone===zone).sort((a,b)=>a.constructor.order-b.constructor.order);
  }
  function showProps(tool,anchor){
    props?.remove();
    const C=tool.constructor;
    props=document.createElement('div');props.id='tool-props';
    props.innerHTML=`<h3></h3>`;props.querySelector('h3').textContent=C.label+' properties';
    if(!C.properties.length&&!C.actions.length){const p=document.createElement('div');p.style.cssText='font-size:12px;color:#7f90a8';p.textContent=C.tooltip||'This tool has no properties.';props.append(p);}
    for(const p of C.properties){
      const label=document.createElement('label');label.append(Object.assign(document.createElement('span'),{textContent:p.label}));
      let input;
      if(p.type==='select'){input=document.createElement('select');for(const o of p.options){const op=document.createElement('option');op.value=o;op.textContent=o;input.append(op);}input.value=String(tool.props[p.key]);}
      else if(p.type==='bool'){input=document.createElement('input');input.type='checkbox';input.checked=!!tool.props[p.key];}
      else{input=document.createElement('input');input.type=p.type==='color'?'color':p.type==='number'?'number':'text';input.value=tool.props[p.key];
        if(p.type==='number'){if(p.min!==undefined)input.min=p.min;if(p.max!==undefined)input.max=p.max;input.step=p.step??1;}}
      input.name=p.key;
      const commit=()=>{const v=p.type==='bool'?input.checked:p.type==='number'?(Number.isFinite(+input.value)?+input.value:p.default):input.value;tool.setProp(p.key,v);};
      input.oninput=commit;input.onchange=commit;
      input.onkeydown=e=>e.stopPropagation();
      label.append(input);props.append(label);
    }
    if(C.actions.length){
      const row=document.createElement('div');row.className='actions';
      for(const a of C.actions){const b=document.createElement('button');b.textContent=a.label;b.onclick=()=>a.run(tool);row.append(b);}
      props.append(row);
    }
    document.body.append(props);
    const r=anchor.getBoundingClientRect(),w=props.offsetWidth,h=props.offsetHeight;
    props.style.left=Math.max(8,Math.min(innerWidth-w-8,r.right+10))+'px';
    props.style.top=Math.max(8,Math.min(innerHeight-h-8,r.top-h/2+r.height/2))+'px';
  }
  function open(x,y){
    close();
    const margin=OUTER+SIZE/2+14;
    const cx=Math.max(margin,Math.min(innerWidth-margin,x)),cy=Math.max(margin,Math.min(innerHeight-margin,y));
    root=document.createElement('div');root.id='radial';
    root.innerHTML='<div class="scrim"></div>';
    const scrim=root.firstChild;
    scrim.onpointerdown=e=>{e.preventDefault();close();};
    scrim.oncontextmenu=e=>{e.preventDefault();};
    const hub=document.createElement('div');hub.className='hub';hub.style.left=cx+'px';hub.style.top=cy+'px';
    const hubText=()=>{hub.innerHTML='';const t=board.tool?.constructor;hub.textContent=t?t.label:'';};
    hubText();root.append(hub);
    for(const r of [INNER,OUTER]){const ring=document.createElement('div');ring.className='ringline';ring.style.cssText=`left:${cx-r}px;top:${cy-r}px;width:${2*r}px;height:${2*r}px`;root.append(ring);}
    for(const [zone,radius,phase] of [['interaction',INNER,0],['creation',OUTER,.5]]){
      const list=ringItems(zone);
      list.forEach((tool,i)=>{
        const C=tool.constructor,a=-Math.PI/2+(i+phase)*2*Math.PI/list.length;
        const b=document.createElement('button');b.className='item '+zone+(board.tool===tool?' current':'');
        b.style.left=(cx+Math.cos(a)*radius)+'px';b.style.top=(cy+Math.sin(a)*radius)+'px';
        b.innerHTML=`<svg viewBox="0 0 24 24">${C.icon}</svg>`;
        if(C.shortcut){const k=document.createElement('kbd');k.textContent=C.shortcut.toUpperCase();b.append(k);}
        b.title=`${C.label}: ${C.tooltip}${C.shortcut?' ['+C.shortcut.toUpperCase()+']':''}  (right-click: properties)`;
        b.onmouseenter=()=>{hub.innerHTML=`<span>${C.label}</span>`;};b.onmouseleave=hubText;
        b.onclick=e=>{e.stopPropagation();close();board.setTool(C.id);};
        b.oncontextmenu=e=>{e.preventDefault();e.stopPropagation();showProps(tool,b);};
        b.onpointerdown=e=>e.stopPropagation();
        root.append(b);
      });
    }
    document.body.append(root);
    addEventListener('keydown',onKey,true);
  }
  board.on('radial',open);
  board.on('dismiss',close);
}
