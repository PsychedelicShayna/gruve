import {RegionTool,rounded} from '../creation.js';
import {icons} from '../icons.js';
export default class EllipseTool extends RegionTool{
  static id='ellipse';static label='Ellipse';static shortcut='o';static order=40;
  static tooltip='Ellipse primitive; drag its bounding box.';static icon=icons.ellipse;
  static defaultSize={w:180,h:120};
  static properties=[
    {key:'color',label:'Stroke',type:'color',default:'#8eaede'},
    {key:'fill',label:'Fill',type:'color',default:'#192435'},
    {key:'strokeWidth',label:'Stroke width',type:'number',default:2,min:.5,max:20,step:.5},
  ];
  build(r){
    const p=this.props;
    return [{op:'create',object:{id:this.board.newId('ellipse'),type:'ellipse',x:rounded(r.x),y:rounded(r.y),w:Math.max(8,rounded(r.w)),h:Math.max(8,rounded(r.h)),color:p.color,fill:p.fill,strokeWidth:+p.strokeWidth}}];
  }
}
