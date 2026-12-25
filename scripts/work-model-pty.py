#!/usr/bin/env python3
"""Observe the OX shell with synthetic sources over a PTY.
Usage: PYTHONPATH=/path/to/pyte python3 scripts/work-model-pty.py BINARY NEW_OUTPUT
"""
import codecs,fcntl,hashlib,json,os,pty,re,select,signal,socket,struct,subprocess,sys,termios,time,traceback
from pathlib import Path
import pyte
binary=Path(sys.argv[1]).resolve(strict=True);root=Path(sys.argv[2]).resolve();root.mkdir(parents=True,exist_ok=False)
result = {
    'host': socket.gethostname(),
    'binary': str(binary),
    'binary_sha256': hashlib.sha256(binary.read_bytes()).hexdigest(),
    'checks': [], 'started': time.time(), 'modes': {},
}
terminals=[]
def check(name,condition):
    if not condition:raise AssertionError(name)
    result['checks'].append(name);print('PASS',name,flush=True)

class Terminal:
    def __init__(self,mode,script=None,cols=160,rows=50):
        self.mode=mode;self.out=root/mode;self.out.mkdir();self.cols=cols;self.rows=rows
        self.raw=bytearray();self.screen=pyte.Screen(cols,rows);self.stream=pyte.Stream(self.screen);self.decoder=codecs.getincrementaldecoder('utf-8')('replace');self.report=self.out/'frames.jsonl';self.reply_tail=b''
        master,slave=pty.openpty();self.master=master;fcntl.ioctl(slave,termios.TIOCSWINSZ,struct.pack('HHHH',rows,cols,0,0))
        env=dict(os.environ);env.update(TERM='xterm-256color',COLORTERM='truecolor',NO_COLOR='1',OX_CODING_AGENT_DIR=str(self.out/'foreign'),OX_RUNTIME_BIN='/fixture-must-not-start-any-runtime')
        self.argv=[str(binary),'--state-dir',str(self.out/'state'),'--mode',mode,'--report',str(self.report)]
        if script:
            p=self.out/'script.json';p.write_text(json.dumps(script,ensure_ascii=False));self.argv+=['--script',str(p)]
        def own_terminal():os.setsid();fcntl.ioctl(0,termios.TIOCSCTTY,0)
        self.process=subprocess.Popen(self.argv,stdin=slave,stdout=slave,stderr=slave,env=env,preexec_fn=own_terminal,cwd=self.out)
        os.close(slave);terminals.append(self);self.wait(lambda f:f and f['model']['frame'] is not None,12)
    def records(self):
        if not self.report.exists():return []
        out=[]
        for line in self.report.read_text().splitlines():
            try:out.append(json.loads(line))
            except ValueError:pass
        return out
    def frame(self):
        fs=[r['value'] for r in self.records() if r.get('kind')=='frame'];return fs[-1] if fs else None
    def pump(self,seconds=.15):
        until=time.monotonic()+seconds
        while time.monotonic()<until:
            if not select.select([self.master],[],[],min(.03,max(0,until-time.monotonic())))[0]:continue
            try:chunk=os.read(self.master,65536)
            except OSError:break
            if not chunk:break
            self.raw.extend(chunk);self.stream.feed(self.decoder.decode(chunk))
            scan=self.reply_tail+chunk
            for _ in re.finditer(rb'\x1b\[6n',scan):os.write(self.master,f'\x1b[{self.screen.cursor.y+1};{self.screen.cursor.x+1}R'.encode())
            self.reply_tail=scan[-3:]
        (self.out/'screen.ansi').write_bytes(self.raw)
    def wait(self,predicate,seconds=5):
        end=time.monotonic()+seconds
        while time.monotonic()<end:
            self.pump(.05);f=self.frame()
            if predicate(f):return f
            if self.process.poll() is not None:raise AssertionError(('shell exited',self.mode,self.process.returncode,self.raw[-3000:].decode('utf-8','replace')))
        self.capture('timeout');raise AssertionError(('no expected frame',self.mode,self.frame(),self.visible()))
    def send(self,text,delay=.2):os.write(self.master,text.encode() if isinstance(text,str) else text);self.pump(delay)
    def visible(self):return '\n'.join(''.join(self.screen.buffer[y][x].data for x in range(self.cols)) for y in range(self.rows))
    def capture(self,label):
        (self.out/(label+'.txt')).write_text(self.visible());(self.out/(label+'.json')).write_text(json.dumps(self.frame(),ensure_ascii=False,indent=2))
    def resize(self,cols,rows):
        self.cols=cols;self.rows=rows;self.screen.resize(lines=rows,columns=cols);fcntl.ioctl(self.master,termios.TIOCSWINSZ,struct.pack('HHHH',rows,cols,0,0));os.kill(self.process.pid,signal.SIGWINCH);self.pump(.4)
    def outer_menu(self,word):
        self.send(b'\x1b');self.send(b'\x1cm');self.send(word);self.send(b'\r',.35)
    def menu(self,word):
        self.outer_menu('Work layout');self.send(word);self.send(b'\r',.35)
    def point(self,work,identity=False):
        f=self.frame();frame=f['model']['frame'];p=frame['placements'][work];c=frame['contexts'][p['context']];rect=c['identity'] if identity else c['body'];
        return (f['main_zone']['left']+rect['x']+1,rect['y']+(0 if identity else 1))
    def click(self,x,y,button=0):self.send(f'\x1b[<{button};{x+1};{y+1}M\x1b[<{button};{x+1};{y+1}m',.3)
    def close(self):
        if self.process.poll() is None:
            self.outer_menu('/quit')
            end=time.monotonic()+8
            while self.process.poll() is None and time.monotonic()<end:self.pump(.1)
        check(self.mode+' clean native shell quit',self.process.poll()==0)
        ends=[r for r in self.records() if r.get('kind')=='evidence_end'];check(self.mode+' observation sink lost no frames',len(ends)==1 and ends[0]['discarded_observations']==0)

try:
    for mode in ['sticky','scroll','inline']:
        t=Terminal(mode);f=t.frame();m=f['model'];t.capture('initial')
        check(mode+' uses actual OX device',f['device']==mode)
        check(mode+' has four unique bodies',len(m['frame']['placements'])==4 and len([c for c in m['frame']['contexts'].values() if c['work']])==4)
        check(mode+' emitted original own bottom names','API 구현' in t.visible() and 'UI 문서' in t.visible())
        before=m['state'];t.send(b'\x1cg');f=t.wait(lambda f:f['model']['layout_mode']);owner=f['model']['return_input_work'];t.send(b'\x1b[C');f=t.frame()
        check(mode+' layout navigation does not move input owner',f['model']['return_input_work']==owner and f['model']['state']==before)
        t.send('m');t.send(b'\x1b[D');t.send(b'\t');f=t.wait(lambda f:f['model']['candidate'] is not None);candidate=f['model']['candidate'];t.capture('candidate')
        t.send(b'\r');f=t.wait(lambda f:f['model']['state']['revision']==candidate['state']['revision']);check(mode+' keyboard candidate equals committed frame',f['model']['state']==candidate['state'] and f['model']['frame']==candidate['frame'])
        t.send(b'\x1b');t.menu('Load synthetic default case');t.wait(lambda f:f['model']['state']['revision']==1 and not f['overlay'])
        before=t.frame()['model']['state'];t.resize(40,16);f=t.wait(lambda f:f['main_zone']['cols']<40);check(mode+' narrow retains one Work body',len(f['model']['frame']['placements'])==1 and f['model']['state']==before)
        t.resize(160,50);t.wait(lambda f:len(f['model']['frame']['placements'])==4);check(mode+' widening retains saved model',t.frame()['model']['state']==before)
        t.menu('Load synthetic nested case');t.wait(lambda f:f['model']['state']['views']['main']['scope'].get('id')=='n0')
        for rows in [16,15,8]:
            t.resize(80,rows);f=t.frame();check(mode+f' six ancestors at {rows} rows keep selected body',f['model']['frame']['placements']['b']['body']['rows']>0 and len(f['model']['frame']['omitted_contexts'])>0)
        t.resize(80,2 if mode=='scroll' else 1);f=t.frame();check(mode+' identity-only has no caret or input',f['model']['caret'] is None and f['model']['input_work'] is None and f['model']['frame']['placements']=={})
        t.capture('identity-only');t.resize(160,50);t.menu('Load synthetic default case');t.wait(lambda f:f['model']['state']['revision']==1)
        if f['mouse_owned'] or mode=='sticky':
            a=t.point('a',True);target=t.frame()['model']['frame']['placements']['c']['body'];x=t.frame()['main_zone']['left']+target['x']+target['cols']//2;y=target['y']+target['rows']-2
            t.send(f'\x1b[<0;{a[0]+1};{a[1]+1}M');t.send(f'\x1b[<32;{x+1};{y+1}M');f=t.wait(lambda f:f['model']['candidate'] is not None);candidate=f['model']['candidate'];t.capture('pointer-candidate')
            t.send(f'\x1b[<0;{x+1};{y+1}m');f=t.wait(lambda f:f['model']['state']['revision']==candidate['state']['revision']);check(mode+' actual pointer candidate equals commit',f['model']['frame']==candidate['frame'] and f['model']['state']==candidate['state'])
            t.menu('Load synthetic default case');t.wait(lambda f:f['model']['state']['revision']==1);a=t.point('a');c=t.point('c');t.send(f'\x1b[<0;{a[0]+1};{a[1]+1}M');t.send(f'\x1b[<32;{c[0]+1};{c[1]+1}M');t.send(f'\x1b[<0;{c[0]+1};{c[1]+1}m');events=[e for e in t.frame()['model']['effects'] if e['kind']=='program_mouse'];check(mode+' actual cross-pane release stays with original Work',len(events)==3 and all(e['work']=='a' for e in events))
        else:check(mode+' keyboard path remains available without mouse capture',not t.frame()['mouse_owned'])
        t.menu('Simulate unavailable read: b');f=t.wait(lambda f:f['model']['works']['b']['availability']['state']=='unreachable');check(mode+' another read failure keeps current input',f['model']['input_work']=='a')
        t.menu('Simulate unavailable read: a');f=t.wait(lambda f:f['model']['works']['a']['availability']['state']=='unreachable');check(mode+' current read failure returns input to navigation',f['model']['input_work'] is None and f['model']['caret'] is None)
        t.menu('Recover same read: a');f=t.wait(lambda f:f['model']['works']['a']['availability']['state']=='ready');check(mode+' read recovery does not replay or select input',f['model']['input_work'] is None and f['model']['effects'][-1]['kind']=='read_retry')
        state=f['model']['state'];drafts={k:v['draft'] for k,v in f['model']['works'].items()};t.menu('Classic view');f=t.wait(lambda f:not f['model']['enabled']);check(mode+' toggle restores existing shell without changing model',f['model']['state']==state)
        t.outer_menu('Work layout');t.send('Show the Work layout');t.send(b'\r',.35);f=t.wait(lambda f:f['model']['enabled']);check(mode+' reopen retains Work drafts',drafts=={k:v['draft'] for k,v in f['model']['works'].items()})
        t.capture('final');result['modes'][mode]={'argv':t.argv,'last_frame':str(t.out/'final.json'),'raw':str(t.out/'screen.ansi')};t.close()
    result['outcome']='passed'
except Exception:
    result['outcome']='failed';result['failure']=traceback.format_exc();print(result['failure'],flush=True)
finally:
    for t in terminals:
        if t.process.poll() is None:
            try:t.capture('failure');t.send(b'\x1b');t.outer_menu('/quit');t.process.wait(timeout=2)
            except Exception:
                os.killpg(t.process.pid,signal.SIGTERM)
                try:t.process.wait(timeout=2)
                except subprocess.TimeoutExpired:os.killpg(t.process.pid,signal.SIGKILL);t.process.wait()
        os.close(t.master)
    result['finished']=time.time();(root/'result.json').write_text(json.dumps(result,ensure_ascii=False,indent=2)+'\n');print(json.dumps({'outcome':result['outcome'],'passed':len(result['checks']),'result':str(root/'result.json')}))
if result['outcome']!='passed':raise SystemExit(1)
