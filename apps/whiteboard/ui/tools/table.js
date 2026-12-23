import {RegionTool,rounded,text} from '../creation.js';
import {icons} from '../icons.js';
export default class TableTool extends RegionTool{
  static id='table';static label='Table';static shortcut='b';static order=70;
  static tooltip='Grid of cells: one row per line, cells separated by | or Tab.';static icon=icons.table;
  static defaultSize={w:420,h:0};
  static editor={caption:'Rows (cells split by | or Tab)'};
  static properties=[
    {key:'color',label:'Outline',type:'color',default:'#8eaede'},
    {key:'fill',label:'Fill',type:'color',default:'#192435'},
    {key:'size',label:'Font size',type:'number',default:15,min:8,max:96},
  ];
  build(r,v){
    const rows=text(v,'text').split('\n').filter(l=>l.trim()).map(l=>l.split(/\||\t/).map(c=>c.trim()));
    if(!rows.length)return null;
    const cols=Math.max(...rows.map(x=>x.length));
    for(const row of rows)while(row.length<cols)row.push('');
    const p=this.props;
    return [{op:'create',object:{id:this.board.newId('table'),type:'table',x:rounded(r.x),y:rounded(r.y),rows,cols,cellW:Math.max(60,Math.floor(r.w/cols)),color:p.color,fill:p.fill,size:+p.size}}];
  }
}
