// The tool framework. A tool is one class in one file under ui/tools/; the board discovers every file listed by
// /ui/tools.json, instantiates its default export with the board API and offers it in the radial menu.
//
//   static id        unique key and the `board.setTool(id)` name
//   static label     name shown in the menu hub
//   static tooltip   one-line description
//   static icon      inner SVG markup for a 24x24 stroke icon (see icons.js)
//   static shortcut  single key, optional
//   static zone      'interaction' (inner ring) | 'creation' (outer ring, the agent's control surface)
//   static order     position within its ring
//   static properties  [{key,label,type:'color'|'number'|'text'|'select'|'bool',default,min,max,step,options}]
//                      edited by right-clicking the tool in the radial menu; persisted per browser
//   static actions   [{label,run(tool)}] buttons shown beneath the properties
//
// Lifecycle: activate() / deactivate(); pointer handlers receive the DOM event and the world point.
// A handler that finishes its job calls `this.board.setTool('select')`.
const KEY='vwb-tool-props';
const stored=()=>{try{return JSON.parse(localStorage.getItem(KEY)||'{}');}catch{return {};}};

export class Tool{
  static id='tool';static label='Tool';static tooltip='';static icon='';static shortcut=null;
  static zone='creation';static order=100;static properties=[];static actions=[];
  constructor(board){
    this.board=board;
    const saved=stored()[this.constructor.id]||{};
    this.props={};
    for(const p of this.constructor.properties)this.props[p.key]=saved[p.key]??p.default;
  }
  setProp(key,value){
    this.props[key]=value;
    const all=stored();all[this.constructor.id]={...all[this.constructor.id],[key]:value};
    try{localStorage.setItem(KEY,JSON.stringify(all));}catch{}
    this.propsChanged?.(key,value);
  }
  activate(){}
  deactivate(){}
  pointerdown(e,p){}
  pointermove(e,p){}
  pointerup(e,p){}
  pointercancel(){}
  keydown(e){return false;}
  // CSS class added to the canvas while this tool is active.
  get cursor(){return '';}
}
