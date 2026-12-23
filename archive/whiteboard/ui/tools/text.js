import {RegionTool,rounded,text} from '../creation.js';
import {icons} from '../icons.js';
export default class TextTool extends RegionTool{
  static id='text';static label='Text';static shortcut='t';static order=20;
  static tooltip='A free text primitive that wraps at the width you drag.';static icon=icons.text;
  static defaultSize={w:260,h:0};
  static editor={caption:'Text'};
  static properties=[
    {key:'color',label:'Colour',type:'color',default:'#dde5f1'},
    {key:'size',label:'Font size',type:'number',default:18,min:8,max:200},
    {key:'font',label:'Font',type:'select',default:'sans',options:['sans','mono']},
    {key:'weight',label:'Weight',type:'select',default:'400',options:['400','600','700']},
  ];
  build(r,v){
    const body=text(v,'text');if(!body.trim())return null;
    const p=this.props;
    return [{op:'create',object:{id:this.board.newId('text'),type:'text',x:rounded(r.x),y:rounded(r.y),w:Math.max(40,rounded(r.w)),text:body,color:p.color,size:+p.size,font:p.font,weight:+p.weight}}];
  }
}
