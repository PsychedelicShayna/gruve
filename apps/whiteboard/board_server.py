"""Persistent loopback board service, version 2. Run through boardctl.py start."""
import argparse
import copy
import atexit
import json
import math
import os
import re
import secrets
from html import escape
from pathlib import Path
import threading
import signal
import time
from http.server import ThreadingHTTPServer, BaseHTTPRequestHandler
from urllib.parse import urlparse, parse_qs
from model import fresh, operation, patch, number, timing, upgrade, presets_of, root_of, layout_inputs, VERSION, move_ids, set_owners, COLOR, require_set, set_members, descendants, anchor_id, validate_entry

ROOT=Path(__file__).parent
parser=argparse.ArgumentParser()
parser.add_argument('--port',type=int,default=8770)
parser.add_argument('--data',type=Path,default=ROOT/'data')
parser.add_argument('--test',action='store_true',help='serve the local browser verification harness')
args=parser.parse_args()
args.data.mkdir(parents=True,exist_ok=True)
STATE=args.data/'scene.json'
lock=threading.Condition()
saved=json.loads(STATE.read_text()) if STATE.exists() else {}
scene=saved.get('scene',fresh());seq=saved.get('seq',0)
UNDO=args.data/'undo.json'
stacks=json.loads(UNDO.read_text()) if UNDO.exists() else saved
undo=stacks.get('undo',[]);redo=stacks.get('redo',[])
marks=saved.get('marks',[])
mark_seq=saved.get('mark_seq',0)
mark_seq=max([mark_seq]+[int(m['id'][1:]) for m in marks if isinstance(m.get('id'),str) and m['id'][1:].isdigit()])
for m in marks:
    if not m.get('id'):
        mark_seq+=1;m['id']='m'+str(mark_seq)
if scene.get('version')!=VERSION:
    # One-time upgrade of a v1.1 scene; the original is kept beside it.
    backup=args.data/f'scene.v{scene.get("version",2)}.json'
    if STATE.exists() and not backup.exists():backup.write_bytes(STATE.read_bytes())
    scene=upgrade(scene);undo=[];redo=[]
    marks=[m for m in marks if not m.get('target') or m['target'] in scene['objects']]
events=[];clients={};receipts={};request_ids={};marks_rev=0
LASER=args.data/'laser.json'
laser=json.loads(LASER.read_text()) if LASER.exists() else None
laser_rev=0
LIBRARY=args.data/'library'
LIBRARY.mkdir(exist_ok=True)
library_rev=0
MARK_BATCHES=5
# Retained in memory only; history.jsonl and scene.json hold the durable record. A client whose
# cursor falls behind the retained events receives a fresh snapshot instead.
EVENT_LIMIT=500;RECEIPT_LIMIT=200;REQUEST_LIMIT=500

def reject_constant(name):
    raise ValueError(f'{name} is not valid JSON; numbers must be finite')

def snapshot():
    return dict(scene=copy.deepcopy(scene),seq=seq,marks=copy.deepcopy(marks),laser=copy.deepcopy(laser),library=library_entries(),presets=preset_summary())

def trim(d,limit):
    for k in list(d)[:max(0,len(d)-limit)]:del d[k]

def preset_summary(sc=None):
    sc=scene if sc is None else sc
    return {name:dict(params=p['params'],doc=p.get('doc',''),builtin=name not in sc.get('presets',{})) for name,p in presets_of(sc).items()}
def library_path(i):
    if not isinstance(i,str) or not re.fullmatch(r'[A-Za-z0-9_-]{1,64}',i):
        raise ValueError('invalid library id')
    return LIBRARY/(i+'.vwset.json')

def library_load(i, staged=None):
    path=library_path(i)
    if staged is not None and i in staged:
        entry=staged[i]
        if entry is None:raise ValueError('unknown library entry')
        return copy.deepcopy(entry)
    if not path.is_file():raise ValueError('unknown library entry')
    return json.loads(path.read_text())

def library_summary(i,entry,byte_count):
    objects=entry['objects'];root=objects.get(entry.get('root'),{})
    return dict(id=i,title=entry['title'],kind=entry['kind'],count=len(objects),
                setCount=sum(o['type']=='set' for o in objects.values()),created=entry.get('created',0),
                bytes=byte_count,color=root.get('color',root.get('fill')))

def library_entries():
    entries=[]
    for path in LIBRARY.glob('*.vwset.json'):
        i=path.name[:-11]
        if not re.fullmatch(r'[A-Za-z0-9_-]{1,64}',i):continue
        entry=json.loads(path.read_text())
        entries.append(library_summary(i,entry,path.stat().st_size))
    return sorted(entries,key=lambda e:(e['created'],e['id']),reverse=True)

def object_box(sc,i):
    o=sc['objects'][i];b=o.get('box')
    if isinstance(b,dict) and all(k in b for k in ('x','y','w','h')):return {k:b[k] for k in ('x','y','w','h')}
    if o['type']=='edge':
        ends=[]
        for k in ('from','to'):
            a=o[k];target=anchor_id(a)
            if target is not None:
                box=object_box(sc,target);ends.append((box['x']+box['w']/2,box['y']+box['h']/2))
            else:ends.append(a[:2])
        return dict(x=min(p[0] for p in ends),y=min(p[1] for p in ends),
                    w=abs(ends[1][0]-ends[0][0]),h=abs(ends[1][1]-ends[0][1]))
    x=y=0;current=i
    while current is not None:
        item=sc['objects'][current];x+=item.get('x',0);y+=item.get('y',0);current=item.get('parent')
    w=o.get('w',o.get('r',0)*2);h=o.get('h',o.get('r',0)*2)
    return dict(x=x,y=y,w=w if isinstance(w,(int,float)) else 0,h=h if isinstance(h,(int,float)) else 0)

def export_entry(sc, c):
    save=c['save'];root=None
    if save=='board':included=set(sc['objects']);kind='board'
    else:
        require_set(sc,save);root=save;kind='set'
        included=descendants(sc,[save]+list(set_members(sc,save)))
        included.update(i for i,o in sc['objects'].items() if o['type']=='edge'
                        and anchor_id(o['from']) in included and anchor_id(o['to']) in included)
    included={i for i in included if sc['objects'][i]['type']!='edge'
              or all(anchor_id(sc['objects'][i][k]) is None or anchor_id(sc['objects'][i][k]) in included for k in ('from','to'))}
    objects={i:{k:copy.deepcopy(v) for k,v in o.items() if k not in ('box','measured','set')}
             for i,o in sc['objects'].items() if i in included}
    for o in objects.values():
        if 'members' in o:o['members']=[i for i in o['members'] if i in objects]
    boxes={i:object_box(sc,i) for i in objects}
    if boxes:
        x=min(b['x'] for b in boxes.values());y=min(b['y'] for b in boxes.values())
        bounds=dict(x=x,y=y,w=max(b['x']+b['w'] for b in boxes.values())-x,h=max(b['y']+b['h'] for b in boxes.values())-y)
    else:bounds=dict(x=0,y=0,w=0,h=0)
    title=c.get('title',sc['objects'][root].get('title','Untitled set') if root else 'Board')
    entry=dict(format='vwset',version=1,title=title,kind=kind,created=time.time()*1000,root=root,
               objects=objects,presets={name:copy.deepcopy(d) for name,d in sc.get('presets',{}).items()
                                      if any(o.get('preset')==name for o in objects.values())},bounds=bounds,preview=c.get('preview',''))
    if 'preview' not in c:
        b=bounds
        svg=[f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{b["x"]} {b["y"]} {max(1,b["w"])} {max(1,b["h"])}">']
        for i,o in objects.items():
            color=escape(o.get('fill',o.get('color','#8eaede')),quote=True)
            if o['type']=='edge':
                ends=[]
                for k in ('from','to'):
                    a=o[k];target=anchor_id(a)
                    if target in boxes:
                        box=boxes[target];ends.append((box['x']+box['w']/2,box['y']+box['h']/2))
                    elif isinstance(a,list):ends.append(a[:2])
                if len(ends)==2:svg.append(f'<line x1="{ends[0][0]}" y1="{ends[0][1]}" x2="{ends[1][0]}" y2="{ends[1][1]}" stroke="{color}"/>')
            elif o.get('parent') is None:
                box=boxes[i]
                svg.append(f'<rect x="{box["x"]}" y="{box["y"]}" width="{box["w"]}" height="{box["h"]}" fill="{color}" opacity="0.5"/>')
        entry['preview']=''.join(svg)+'</svg>'
    validate_entry(entry)
    return entry

def new_library_id():
    value=int(time.time()*1000);digits='0123456789abcdefghijklmnopqrstuvwxyz';stamp=''
    while value:stamp=digits[value%36]+stamp;value//=36
    return 'lib-'+stamp+secrets.token_hex(4)

def library_change(sc,c,staged,details):
    actions=[k for k in ('save','insert','delete','import','rename') if k in c]
    if len(actions)!=1:raise ValueError('library needs exactly one save, insert, delete, import or rename')
    action=actions[0]
    if action=='insert':
        entry=library_load(c['insert'],staged)
        return operation(sc,{'op':'insert','entry':entry,**{k:c[k] for k in ('at','into') if k in c}},details)
    if action in ('save','import'):
        entry=export_entry(sc,c) if action=='save' else copy.deepcopy(c['import'])
        validate_entry(entry)
        entry.setdefault('created',time.time()*1000)
        i=new_library_id()
        while library_path(i).exists() or i in staged:i=new_library_id()
        staged[i]=entry
        details['library']=library_summary(i,entry,len(json.dumps(entry,separators=(',',':')).encode()))
    else:
        i=c[action];entry=library_load(i,staged)
        if action=='delete':staged[i]=None
        else:
            entry['title']=c.get('title');validate_entry(entry);staged[i]=entry
            details['library']=library_summary(i,entry,len(json.dumps(entry,separators=(',',':')).encode()))
    return []

def history_command(c):
    if isinstance(c.get('entry'),dict):
        return {**c,'entry':f'<elided {len(c["entry"].get("objects",{}))} objects>'}
    if c.get('op')=='library' and isinstance(c.get('import'),dict):
        return {**c,'import':f'<elided {len(c["import"].get("objects",{}))} objects>'}
    return c


CLIENT_STALE_MS=10000

def visible_view():
    # Visible tabs checkpoint every ~1.5 s; hidden or closed tabs stop, so an old ack is not a view anyone sees.
    now=time.time()*1000
    live=[c for c in clients.values() if c.get('visible') and c.get('view') and now-c['seen']<CLIENT_STALE_MS]
    return max(live,key=lambda c:c['seen'])['view'] if live else None

def laser_change(previous, data, sc):
    now=time.time()*1000
    state=copy.deepcopy(previous) if previous is not None else dict(visible=False,held=False,x=0,y=0,color='#40e0d0',target=None,set=None,trail=[],at=now,by='')
    if data.get('clear') is True:
        state.update(visible=False,held=False,trail=[],at=now,by=str(data.get('client','agent'))[:120])
        return state
    x=number(data['x'],'x');y=number(data['y'],'y')
    held=data.get('held')
    if type(held) is not bool:raise ValueError('held must be boolean')
    color=data.get('color',state['color'])
    if not isinstance(color,str) or not COLOR.fullmatch(color):raise ValueError('color must be a colour')
    target=data.get('target')
    if not isinstance(target,str) or target not in sc['objects']:target=None
    containing=[]
    for i,o in sc['objects'].items():
        b=o.get('box')
        if o['type']=='set' and isinstance(b,dict) and all(k in b for k in ('x','y','w','h')):
            if b['x']<=x<=b['x']+b['w'] and b['y']<=y<=b['y']+b['h']:
                containing.append((b['w']*b['h'],i))
    trail=state['trail']
    if held:
        if not state['held']:trail=[]
        trail=(trail+[[x,y,now]])[-48:]
    state.update(visible=True,held=held,x=x,y=y,color=color,target=target,
                 set=min(containing)[1] if containing else None,trail=trail,at=now,by=str(data.get('client','agent'))[:120])
    return state

def laser_command(c):
    if c.get('clear') is True:return {'clear':True}
    at=c.get('at')
    if not isinstance(at,list) or len(at)!=2:raise ValueError('laser at must be [x,y]')
    return dict(x=at[0],y=at[1],held=False,**({'color':c['color']} if 'color' in c else {}))

def mark_point(data, sc):
    x=number(data['x'],'x');y=number(data['y'],'y')
    target=data.get('target')
    if not isinstance(target,str) or target not in sc['objects']:target=None
    offset=None
    if target:
        supplied=data.get('offset')
        if supplied is not None:
            if not isinstance(supplied,list) or len(supplied)!=2:raise ValueError('offset must be [dx, dy]')
            offset=[number(supplied[0],'offset dx'),number(supplied[1],'offset dy')]
        else:
            o=sc['objects'][target];box=o.get('box',{})
            # Browser origins include ancestor transforms and resolved layout.
            ox=box.get('ox');oy=box.get('oy')
            if ox is None or oy is None:
                ox=oy=0;current=target
                while current is not None:
                    obj=sc['objects'][current];ox+=obj.get('x',0);oy+=obj.get('y',0);current=obj.get('parent')
            offset=[x-ox,y-oy]
    return dict(x=x,y=y,target=target,offset=offset)

def mark_note(note):
    if not isinstance(note,str) or len(note)>2000:raise ValueError('note must be text')
    return note

def mark_change(ms, counter, data, sc):
    if data.get('clear') is True:
        ms.clear();return counter,None
    if 'add' in data:
        add=data['add']
        point=mark_point(add,sc);note=mark_note(add.get('note',''))
        unread=[m for m in ms if not m['read']]
        batch=unread[0]['batch'] if unread else max([0]+[m['batch'] for m in ms])+1
        n=max([0]+[m['n'] for m in unread if m['batch']==batch])+1
        counter+=1
        m=dict(id='m'+str(counter),n=n,batch=batch,**point,note=note,at=time.time()*1000,read=False)
        ms.append(m)
        keep=set(sorted({m['batch'] for m in ms})[-MARK_BATCHES:])
        ms[:]=[m for m in ms if m['batch'] in keep]
        return counter,m
    ref=data.get('id')
    m=next((m for m in ms if m['id']==ref),None)
    if m is None:raise ValueError('unknown mark')
    if data.get('delete') is True:ms.remove(m);return counter,None
    if 'move' in data:m.update(mark_point(data['move'],sc))
    elif 'note' in data:m['note']=mark_note(data['note'])
    else:raise ValueError('mark needs add, move, note, delete or clear')
    return counter,m

def http_mark(data):
    global marks,mark_seq,marks_rev
    if data.get('clear'):command={'clear':True}
    elif 'delete' in data:command={'id':data['delete'],'delete':True}
    elif isinstance(data.get('move'),dict):command={'id':data['move'].get('id'),'move':data['move']}
    elif isinstance(data.get('update'),dict):
        ref=data['update']
        i=ref.get('id')
        if i is None:i=next((m['id'] for m in marks if m['batch']==ref.get('batch') and m['n']==ref.get('n')),None)
        command={'id':i,'note':data.get('note','')}
    else:command={'add':data}
    candidate=copy.deepcopy(marks)
    counter,m=mark_change(candidate,mark_seq,command,scene)
    marks=candidate;mark_seq=counter;marks_rev+=1;persist();lock.notify_all()
    return dict(ok=True,mark=m) if m is not None else dict(ok=True)

def take_marks(consume):
    global marks_rev
    unread=[m for m in marks if not m['read']]
    if consume and unread:
        for m in unread:m['read']=True
        marks_rev+=1;persist();lock.notify_all()
    return copy.deepcopy(unread)


undo_deadline=None
undo_io=threading.Lock()

def write_json(path,value):
    tmp=path.with_suffix('.tmp')
    tmp.write_text(json.dumps(value,separators=(',',':')))
    os.replace(tmp,path)

def flush_undo():
    global undo_deadline
    # Serialize writers, then capture the immutable history snapshots under the scene lock.
    with undo_io:
        with lock:
            value=dict(undo=undo[-30:],redo=redo[-30:])
            undo_deadline=None
        write_json(UNDO,value)

def undo_writer():
    while True:
        with lock:
            while undo_deadline is None:lock.wait()
            delay=undo_deadline-time.monotonic()
            if delay>0:lock.wait(delay);continue
        flush_undo()

def persist(history=False):
    global undo_deadline
    write_json(STATE,dict(scene=scene,seq=seq,marks=marks,mark_seq=mark_seq))
    if history:
        undo_deadline=time.monotonic()+1.1
        lock.notify_all()

# Preserve embedded legacy history before any compact scene write.
if not UNDO.exists():flush_undo()
atexit.register(flush_undo)
threading.Thread(target=undo_writer,daemon=True).start()
for sig in (signal.SIGTERM,signal.SIGINT):
    signal.signal(sig,lambda *_:exit(0))

def commit(payload):
    global scene,seq,undo,redo,marks,mark_seq,marks_rev,laser,laser_rev,library_rev
    commands=payload.get('commands') if isinstance(payload,dict) and 'commands' in payload else payload
    commands=commands if isinstance(commands,list) else [commands]
    rid=payload.get('requestId') if isinstance(payload,dict) else None
    if rid is not None and not isinstance(rid,str):raise ValueError('requestId must be a string')
    if not 1<=len(commands)<=200:raise ValueError('send 1..200 commands per request')
    with lock:
        if rid and rid in request_ids:return request_ids[rid]
        candidate=copy.deepcopy(scene);u=list(undo);r=list(redo);pending=[]
        candidate_marks=copy.deepcopy(marks);candidate_mark_seq=mark_seq
        details={}
        candidate_laser=copy.deepcopy(laser);laser_changed=False
        staged_library={}
        for c in commands:
            before=copy.deepcopy(candidate)
            if not isinstance(c,dict):raise ValueError('command must be an object')
            op=c.get('op')
            if op in ('undo','redo'):
                duration,stagger=timing(c)
                src,dst=(u,r) if op=='undo' else (r,u)
                if not src:raise ValueError('nothing to '+op)
                dst.append(before);candidate=copy.deepcopy(src.pop());selected=[]
                if layout_inputs(candidate)!=layout_inputs(before):candidate['layout_origins_stale']=True
                if before.get('world_positions_stale') or before['physics']['enabled'] or candidate['physics']['enabled']:
                    candidate['world_positions_stale']=True
            elif op=='mark':
                candidate_mark_seq,_=mark_change(candidate_marks,candidate_mark_seq,c,candidate)
                selected=[];duration,stagger=timing(c)
            elif op=='laser':
                candidate_laser=laser_change(candidate_laser,laser_command(c),candidate);laser_changed=True
                selected=[];duration,stagger=timing(c)
            elif op=='library':
                selected=library_change(candidate,c,staged_library,details)
                duration,stagger=timing(c)
                if candidate!=before:u.append(before);u=u[-30:];r=[]
            else:
                selected=operation(candidate,c,details)
                duration,stagger=timing(c)
                if candidate!=before:u.append(before);u=u[-30:];r=[]
            delta=copy.deepcopy(patch(before,candidate))
            # Semantic commands still apply when browser physics has changed positions
            # beyond the last server checkpoint, even if the server diff is empty.
            if op in ('move','layout','set','impulse'):
                if op=='move':
                    affected=selected if isinstance(c.get('to'),dict) else move_ids(candidate, selected)
                    affected=[i for i in affected if candidate['objects'][i]['type']!='edge']
                elif op=='impulse':
                    affected=list(dict.fromkeys(root_of(candidate, i) for i in selected))
                else:
                    affected=selected
                if op in ('layout','impulse'):
                    affected=[i for i in affected if candidate['objects'][i]['type'] not in ('edge','set')]
                known={o['id'] for o in delta['upsert']}
                for i in affected:
                    if i not in known:delta['upsert'].append(copy.deepcopy(candidate['objects'][i]))
                    fields=['x','y','z'] if op in ('move','layout') else ['vx','vy','body'] if op=='impulse' else list(c.get('props',{}))
                    delta['fields'][i]=list(set(delta['fields'].get(i,[]))|set(fields))
            event=dict(op=op,patch=delta,selected=selected.copy(),duration=duration,stagger=stagger,command=history_command(c))
            # The browser's preset catalog (used by the editor) only comes with snapshots otherwise.
            if candidate.get('presets')!=before.get('presets'):event['presets']=preset_summary(candidate)
            pending.append(event)
        # Commit the complete validated sequence, then publish individual events.
        for i,entry in staged_library.items():
            path=library_path(i)
            if entry is None:path.unlink(missing_ok=True)
            else:write_json(path,entry)
        if staged_library:library_rev+=1
        scene=candidate;undo=u;redo=r
        if candidate_marks!=marks:
            marks=candidate_marks;marks_rev+=1
        mark_seq=candidate_mark_seq
        if laser_changed:
            laser=candidate_laser;laser_rev+=1;write_json(LASER,laser)
        # A mark whose object is gone keeps its world point but no longer follows a target.
        orphaned=[m for m in marks if m.get('target') and m['target'] not in scene['objects']]
        for m in orphaned:m['target']=None;m['offset']=None
        if orphaned:marks_rev+=1
        now=time.time()*1000
        for e in pending:
            seq+=1;e.update(seq=seq,accepted=now);events.append(e)
            receipts[seq]={'accepted':now,'op':e['op']}
        del events[:max(0,len(events)-EVENT_LIMIT)];trim(receipts,RECEIPT_LIMIT)
        persist(history=True)
        with (args.data/'history.jsonl').open('a') as f:
            for c,e in zip(commands,pending):f.write(json.dumps(dict(seq=e['seq'],accepted=now,command=history_command(c)))+'\n')
        lock.notify_all()
        result={'ok':True,'first':pending[0]['seq'],'last':seq,'counts':[len(e['selected']) for e in pending],**details}
        if rid:request_ids[rid]=result;trim(request_ids,REQUEST_LIMIT)
        return result

class Handler(BaseHTTPRequestHandler):
    def log_message(self,*args):pass
    def json(self,data,code=200):
        body=json.dumps(data).encode();self.send_response(code);self.send_header('Content-Type','application/json');self.send_header('Cache-Control','no-store');self.send_header('Content-Length',str(len(body)));self.end_headers();self.wfile.write(body)
    def content(self,body,mime,headers=None):
        self.send_response(200);self.send_header('Content-Type',mime);self.send_header('Cache-Control','no-store')
        for k,v in (headers or {}).items():self.send_header(k,v)
        self.send_header('Content-Length',str(len(body)));self.end_headers();self.wfile.write(body)
    def allowed(self):
        return self.headers.get('Host') in (f'127.0.0.1:{args.port}',f'localhost:{args.port}') and self.headers.get('Origin') in (None,f'http://127.0.0.1:{args.port}',f'http://localhost:{args.port}')
    def do_GET(self):
        if not self.allowed():return self.json({'error':'local origin required'},403)
        url=urlparse(self.path);path=url.path;query=parse_qs(url.query)
        if path=='/state':
            with lock:
                owners=set_owners(scene)
                objects={i:{**o,**({'set':owners[i]} if i in owners else {})} for i,o in scene['objects'].items()}
                return self.json(dict(seq=seq,view=visible_view(),marks=[m for m in marks if not m['read']],laser=laser,**{**scene,'objects':objects,'presets':preset_summary()}))
        if path=='/status':
            with lock:return self.json(dict(version=3,features=['sets','marks','laser','library'],seq=seq,objects=len(scene['objects']),view=visible_view(),clients=clients,receipts={str(k):v for k,v in list(receipts.items())[-200:]}))
        if path=='/presets':
            with lock:return self.json(dict(presets=presets_of(scene)))
        if path=='/marks':
            with lock:return self.json(dict(marks=copy.deepcopy(marks) if query.get('all')==['1'] else take_marks(query.get('take',['1'])[0]!='0'),view=visible_view()))
        if path=='/laser':
            with lock:return self.json(laser if laser is not None else {'visible':False})
        if path=='/library':
            with lock:return self.json(dict(entries=library_entries()))
        if path.startswith('/library/'):
            try:
                parts=path.split('/')
                if len(parts) not in (3,4) or (len(parts)==4 and parts[3]!='preview.svg'):return self.json({'error':'not found'},404)
                with lock:entry=library_load(parts[2])
                if len(parts)==4:
                    return self.content(entry.get('preview','').encode(),'image/svg+xml',
                                        {'Content-Security-Policy':"sandbox; default-src 'none'; style-src 'unsafe-inline'"})
                slug=re.sub(r'[^A-Za-z0-9_-]+','-',entry['title']).strip('-')[:80] or 'whiteboard'
                return self.content(json.dumps(entry).encode(),'application/json',
                                    {'Content-Disposition':f'attachment; filename="{slug}.vwset.json"'})
            except (ValueError,KeyError):return self.json({'error':'unknown library entry'},400)
        if path=='/events':
            self.send_response(200);self.send_header('Content-Type','text/event-stream');self.send_header('Cache-Control','no-cache');self.end_headers()
            with lock:initial=snapshot();cursor=seq;marks_seen=marks_rev;laser_seen=laser_rev;library_seen=library_rev
            try:
                self.wfile.write(('event: snapshot\ndata: '+json.dumps(initial)+'\n\n').encode());self.wfile.flush()
                while True:
                    resync=None;laser_now=None;library_now=None
                    with lock:
                        if not [e for e in events if e['seq']>cursor] and marks_seen==marks_rev and laser_seen==laser_rev and library_seen==library_rev:lock.wait(10)
                        if events and events[0]['seq']>cursor+1:
                            # Missed events were trimmed: resend the whole scene.
                            resync=snapshot();cursor=seq;marks_seen=marks_rev;laser_seen=laser_rev;library_seen=library_rev;batch=[];marks_now=None
                        else:
                            batch=[e for e in events if e['seq']>cursor]
                            marks_now=copy.deepcopy(marks) if marks_seen!=marks_rev else None;marks_seen=marks_rev
                            laser_now=copy.deepcopy(laser) if laser_seen!=laser_rev else None;laser_seen=laser_rev
                            library_now=library_entries() if library_seen!=library_rev else None;library_seen=library_rev
                    if resync:self.wfile.write(('event: snapshot\ndata: '+json.dumps(resync)+'\n\n').encode())
                    elif not batch and marks_now is None and laser_now is None and library_now is None:self.wfile.write(b': heartbeat\n\n')
                    for e in batch:
                        self.wfile.write(('data: '+json.dumps(e)+'\n\n').encode());cursor=e['seq']
                    if marks_now is not None:self.wfile.write(('event: marks\ndata: '+json.dumps(marks_now)+'\n\n').encode())
                    if laser_now is not None:self.wfile.write(('event: laser\ndata: '+json.dumps(laser_now)+'\n\n').encode())
                    if library_now is not None:self.wfile.write(('event: library\ndata: '+json.dumps(library_now)+'\n\n').encode())
                    self.wfile.flush()
            except (BrokenPipeError,ConnectionResetError):pass
            return
        files={'/':'board.html','/board.js':'board.js','/engine.js':'engine.js','/camera.js':'camera.js','/board.css':'board.css'}
        if args.test:files['/test-browser.html']='test-browser.html'
        if path=='/ui/tools.json':
            return self.json(sorted(file.name for file in (ROOT/'ui'/'tools').glob('*.js') if file.is_file()))
        if re.fullmatch(r'/ui/[A-Za-z0-9_./-]+\.(js|css|svg)',path) and '..' not in path.split('/'):
            file=ROOT/path[1:]
            if not file.resolve().is_relative_to((ROOT/'ui').resolve()) or not file.is_file():
                return self.json({'error':'not found'},404)
            mime={'.js':'application/javascript','.css':'text/css','.svg':'image/svg+xml'}[file.suffix]
            return self.content(file.read_bytes(),mime)
        if path not in files:return self.json({'error':'not found'},404)
        file=ROOT/files[path];content=file.read_bytes();self.send_response(200)
        self.send_header('Content-Type','text/html' if path=='/' or path.endswith('.html') else 'text/css' if path.endswith('.css') else 'application/javascript')
        self.send_header('Cache-Control','no-store');self.send_header('Content-Length',str(len(content)));self.end_headers();self.wfile.write(content)
    def do_POST(self):
        global scene,laser,laser_rev
        if not self.allowed():return self.json({'error':'local origin required'},403)
        try:
            length=int(self.headers.get('Content-Length','0'))
            limit=8_000_000 if self.path=='/commands' else 2_000_000
            if not 0<length<=limit:raise ValueError('payload exceeds '+str(limit)+' bytes')
            data=json.loads(self.rfile.read(length),parse_constant=reject_constant)
            if not isinstance(data,(dict,list)):raise ValueError('body must be a JSON object or array')
            if length>2_000_000:
                commands=data.get('commands',data) if isinstance(data,dict) else data
                commands=commands if isinstance(commands,list) else [commands]
                if not any(isinstance(c,dict) and c.get('op')=='library' and 'import' in c for c in commands):
                    raise ValueError('payload exceeds 2MB; only library import permits larger requests')
            if self.path in ('/marks','/ack','/laser') and not isinstance(data,dict):raise ValueError('body must be a JSON object')
            if args.test and self.path=='/test-report':
                (args.data/'browser-report.json').write_text(json.dumps(data,indent=2))
                return self.json({'ok':True})
            if self.path=='/commands':return self.json(commit(data))
            if self.path=='/marks':
                with lock:
                    return self.json(http_mark(data))
            if self.path=='/laser':
                with lock:
                    candidate=laser_change(laser,data,scene)
                    laser=candidate;laser_rev+=1
                    if not laser['held']:write_json(LASER,laser)
                    lock.notify_all()
                    return self.json(laser)
            if self.path=='/ack':
                with lock:
                    client=str(data['client'])[:120];stage=data['stage'];n=int(data['seq'])
                    view=data.get('view')
                    if isinstance(view,dict):view={k:(str(view[k])[:8] if k=='mode' else number(view[k],k)) for k in ('cx','cy','cz','zoom','w','h','mode','yaw','pitch') if k in view}
                    # Validate everything the ack reports before any of it touches the scene.
                    timestamp=None
                    if stage in ('firstFrame','done') and n in receipts:
                        timestamp=float(data['time'])
                        if not math.isfinite(timestamp):raise ValueError('invalid timestamp')
                    updates=[];removals=[]
                    if stage in ('done','checkpoint') and n==seq and data.get('visible'):
                        for i,p in (data.get('positions') or {}).items():
                            o=scene['objects'].get(i)
                            if o and o.get('parent') is None and o['type'] not in ('set','edge') and isinstance(p,dict):
                                updates+=[(o,k,number(p[k],k)) for k in ('x','y','z','vx','vy') if k in p]
                        for i,m in (data.get('measured') or {}).items():
                            if i in scene['objects'] and isinstance(m,dict):
                                clean={k:number(m[k],k) for k in ('w','h','contentW','contentH') if k in m};clean['overflow']=bool(m.get('overflow'))
                                updates.append((scene['objects'][i],'measured',clean))
                        for i,b in (data.get('boxes') or {}).items():
                            if i in scene['objects'] and isinstance(b,dict):
                                updates.append((scene['objects'][i],'box',{k:number(b[k],k) for k in ('x','y','w','h','ox','oy') if k in b}))
                        for key, report in (('measured',data.get('measured')),('box',data.get('boxes'))):
                            if isinstance(report,dict):
                                removals.extend((o,key) for i,o in scene['objects'].items() if key in o and i not in report)
                    previous=clients.pop(client,{})
                    clients[client]={'seen':time.time()*1000,'seq':n,'stage':stage,'visible':data.get('visible',False),'view':view if view else previous.get('view')}
                    trim(clients,20)
                    if timestamp is not None:
                        receipts[n].setdefault(client,{}).setdefault(stage+'Ms',round(timestamp-receipts[n]['accepted'],1))
                    changed=False
                    for o,k,v in updates:
                        if o.get(k,0 if k not in ('box','measured') else None)!=v:o[k]=v;changed=True
                    for o,k in removals:
                        del o[k];changed=True
                    if stage in ('done','checkpoint') and n==seq and data.get('visible') and isinstance(data.get('boxes'),dict):
                        boxes=data['boxes']
                        needs=(i for i,o in scene['objects'].items()
                               if o.get('layout') or (o.get('parent') is not None and scene['objects'][o['parent']].get('layout')))
                        if all(isinstance(boxes.get(i),dict) and 'ox' in boxes[i] and 'oy' in boxes[i] for i in needs):
                            if scene.pop('layout_origins_stale',False):changed=True
                    if (stage in ('done','checkpoint') and n==seq and data.get('visible')
                            and not scene['physics']['enabled'] and isinstance(data.get('positions'),dict)):
                        positions=data['positions']
                        roots=(i for i,o in scene['objects'].items() if o.get('parent') is None and o['type'] not in ('set','edge'))
                        if all(isinstance(positions.get(i),dict) and all(k in positions[i] for k in ('x','y','z')) for i in roots):
                            if scene.pop('world_positions_stale',False):changed=True
                    if changed:persist()
                return self.json({'ok':True})
            return self.json({'error':'not found'},404)
        except (ValueError,KeyError,TypeError,IndexError,AttributeError,RecursionError) as e:return self.json({'error':str(e)},400)
        except Exception as e:return self.json({'error':f'internal error {type(e).__name__}: {e}'},500)

if __name__=='__main__':ThreadingHTTPServer(('127.0.0.1',args.port),Handler).serve_forever()
