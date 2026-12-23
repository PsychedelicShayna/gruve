import {RegionTool,rounded,text} from '../creation.js';
import {icons} from '../icons.js';
export default class ListTool extends RegionTool{
  static id='list';static label='List';static shortcut='i';static order=80;
  static tooltip='Bulleted lines in a box: one line per item.';static icon=icons.list;
  static defaultSize={w:260,h:0};
  static editor={title:true,caption:'Items (one per line)'};
  static properties=[
    {key:'color',label:'Outline',type:'color',default:'#8eaede'},
    {key:'fill',label:'Fill',type:'color',default:'#192435'},
    {key:'size',label:'Font size',type:'number',default:16,min:8,max:96},
  ];
  build(r,v,dragged){
    const title=text(v,'title').trim(),items=text(v,'text').split('\n').map(s=>s.trim()).filter(Boolean);
    if(!title&&!items.length)return null;
    const id=this.board.newId('list'),p=this.props;
    const object={id,type:'list',x:rounded(r.x),y:rounded(r.y),w:Math.max(120,rounded(r.w)),items,color:p.color,fill:p.fill,size:+p.size};
    if(title)object.title=title;
    const commands=[{op:'create',object}];
    if(dragged&&r.h>40)commands.push({op:'set',select:id,props:{h:rounded(r.h)}});
    return commands;
  }
}
