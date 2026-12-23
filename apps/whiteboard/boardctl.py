#!/usr/bin/env python3
"""Dependency-free board driver: send JSON, inspect state/marks/laser, or list/save/insert/import/export library entries."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import time
import urllib.request
import urllib.error

ROOT=Path(__file__).parent
p=argparse.ArgumentParser(description=__doc__)
p.add_argument('--port',type=int,default=8770)
p.add_argument('--data',type=Path,default=Path(os.environ.get('VOICE_WHITEBOARD_DATA') or ROOT/'data'),help='start: scene directory (default $VOICE_WHITEBOARD_DATA, else data/ beside this script)')
p.add_argument('action',choices=['start','send','state','status','open','marks','laser','library'])
p.add_argument('json',nargs='?')
p.add_argument('args',nargs='*',help='library: export ID, import FILE, save SET|board, insert ID')
p.add_argument('--all',action='store_true',help='marks: include read marks without consuming')
p.add_argument('--out',default='-',help='library export: output file, or - for stdout')
p.add_argument('--title',help='library save: entry title')
p.add_argument('--at',help='library insert: bounds center x,y')
p.add_argument('--into',help='library insert: destination set id')
p.add_argument('--wait',action='store_true',help='wait for a browser completion acknowledgment, up to 10 seconds')
p.add_argument('--peek',action='store_true',help='marks: list unread marks without consuming them')
a=p.parse_args();url=f'http://127.0.0.1:{a.port}'
def get(path):return json.load(urllib.request.urlopen(url+path,timeout=2))
def post(payload):
    body=json.dumps(payload).encode()
    return json.load(urllib.request.urlopen(urllib.request.Request(url+'/commands',data=body,headers={'Content-Type':'application/json'}),timeout=5))
try:
    if a.action=='start':
        try:status=get('/status')
        except (OSError,urllib.error.URLError):
            data=a.data.expanduser();data.mkdir(parents=True,exist_ok=True)
            with (data/'server.log').open('ab') as out:
                subprocess.Popen([sys.executable,str(ROOT/'board_server.py'),'--port',str(a.port),'--data',str(data)],stdin=subprocess.DEVNULL,stdout=out,stderr=out,start_new_session=True)
            for _ in range(30):
                try:status=get('/status');break
                except (OSError,urllib.error.URLError):time.sleep(.1)
            else:raise RuntimeError(f'server did not start; read {data}/server.log')
        if status.get('version')!=3:raise RuntimeError('port is occupied by another service or an older board')
        print(json.dumps({'url':url,'version':status['version'],'objects':status['objects']}))
    elif a.action=='open':subprocess.run(['xdg-open',url],check=True)
    elif a.action in ('state','status','laser'):print(json.dumps(get('/'+a.action)))
    elif a.action=='marks':print(json.dumps(get('/marks?all=1' if a.all else '/marks?take='+('0' if a.peek else '1'))))
    elif a.action=='library':
        if not a.json:print(json.dumps(get('/library')))
        elif a.json.startswith('{'):
            command=json.loads(a.json);command['op']='library';print(json.dumps(post(command)))
        else:
            sub=a.json
            if sub not in ('export','import','save','insert') or len(a.args)!=1:
                raise ValueError('library: export ID, import FILE, save SET|board, insert ID')
            value=a.args[0]
            if sub=='export':
                from urllib.parse import quote
                with urllib.request.urlopen(url+'/library/'+quote(value,safe=''),timeout=5) as response:content=response.read()
                if a.out=='-':print(content.decode())
                else:Path(a.out).expanduser().write_bytes(content)
            else:
                command={'op':'library',sub:json.loads(Path(value).expanduser().read_text()) if sub=='import' else value}
                if a.title is not None:command['title']=a.title
                if a.into is not None:command['into']=a.into
                if a.at is not None:command['at']=[float(v) for v in a.at.split(',')]
                print(json.dumps(post(command)))
    else:
        payload=json.loads(a.json if a.json else sys.stdin.read())
        result=post(payload)
        if a.wait:
            end=time.monotonic()+10
            while time.monotonic()<end:
                receipt=get('/status')['receipts'].get(str(result['last']),{})
                if any(isinstance(v,dict) and 'doneMs' in v for v in receipt.values()):result['receipt']=receipt;break
                time.sleep(.025)
            else:result['warning']='No completion acknowledgment within 10 seconds'
        print(json.dumps(result))
except urllib.error.HTTPError as e:
    print(e.read().decode(),file=sys.stderr);sys.exit(1)
except Exception as e:
    print(str(e),file=sys.stderr);sys.exit(1)
