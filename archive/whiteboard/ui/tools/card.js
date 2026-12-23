import {RegionTool,rounded,text} from '../creation.js';
import {icons} from '../icons.js';
export default class CardTool extends RegionTool{
  static id='card';static label='Card';static shortcut='c';static order=10;
  static tooltip='Titled text box. Drag its size, type the text, Enter.';static icon=icons.card;
  static defaultSize={w:260,h:0};
  static editor={title:true,caption:'Text'};
  static properties=[
    {key:'color',label:'Outline',type:'color',default:'#8eaede'},
    {key:'fill',label:'Fill',type:'color',default:'#192435'},
    {key:'size',label:'Font size',type:'number',default:16,min:8,max:96},
  ];
  build(r,v,dragged){
    const title=text(v,'title').trim(),body=text(v,'text');
    if(!title&&!body.trim())return null;
    const id=this.board.newId('card'),p=this.props;
    const object={id,type:'card',x:rounded(r.x),y:rounded(r.y),w:Math.max(120,rounded(r.w)),color:p.color,fill:p.fill,size:+p.size};
    if(title)object.title=title;if(body)object.text=body;
    const commands=[{op:'create',object}];
    if(dragged&&r.h>40)commands.push({op:'set',select:id,props:{h:rounded(r.h)}});
    return commands;
  }
}
