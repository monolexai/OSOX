const fs=require('node:fs'),path=require('node:path'),assert=require('node:assert/strict'),crypto=require('node:crypto'),os=require('node:os');
const {spawnSync}=require('node:child_process'),{pathToFileURL}=require('node:url');
const {chromium} = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
const [native,cli,html,output]=process.argv.slice(2);fs.mkdirSync(output,{recursive:false});
const sha=p=>crypto.createHash('sha256').update(fs.readFileSync(p)).digest('hex');
const report = {
  host: os.hostname(),
  native_sha256: sha(native),
  cli_sha256: sha(cli),
  html_sha256: sha(html),
  cases: [], commands: [], requests: [], errors: [],
};
let browser;
function call(exe,args,name){const r=spawnSync(exe,args,{encoding:'utf8',env:{...process.env,OX_CODING_AGENT_DIR:path.join(output,'isolated-settings')}});fs.writeFileSync(path.join(output,name+'.stdout'),r.stdout);fs.writeFileSync(path.join(output,name+'.stderr'),r.stderr);report.commands.push({argv:[exe,...args],exit:r.status});assert.equal(r.status,0,r.stderr+r.stdout);return JSON.parse(r.stdout);}
(async()=>{
 browser = await chromium.launch({channel: 'chrome', headless: true});
 const page = await browser.newPage();
 page.on('request',r=>{if(/^https?:/.test(r.url()))report.requests.push(r.url())});page.on('pageerror',e=>report.errors.push(e.message));
 await page.goto(pathToFileURL(html).href);await page.waitForFunction(()=>document.getElementById('engine').textContent.includes('실행 중'));
 const cases=[['ordinary',[],160,50],['same-group',[{action:'move',unit:{kind:'work',id:'a'},target:'b',edge:'right'},{action:'commit'}],160,50],['cross-group',[{action:'move',unit:{kind:'work',id:'a'},target:'c',edge:'below'},{action:'commit'}],160,50],['control',[{action:'move',unit:{kind:'work',id:'b'},target:'c',edge:'right'},{action:'commit'}],160,50],...([16,15,8,2,1,0].map(rows=>['nested-'+rows,[{action:'reset',case:'nested'}],80,rows])),['group-move',[{action:'apply',expected_revision:null,commands:[{op:'relation.move',from:{kind:'workspace',id:'mac'},to:{kind:'workspace',id:'win'},member:{kind:'group',id:'api'}}]}],160,50]];
 for(const [name,intents,cols,rows] of cases){
  const input=path.join(output,name+'.intents.json');fs.writeFileSync(input,JSON.stringify(intents));const replay=call(native,['--replay',input,'--cols',String(cols),'--rows',String(rows)],name+'-native');assert(replay.snapshots.every(s=>s.refused===null));const n=replay.final;
  const snapshot=path.join(output,name+'.state.json'),metrics=path.join(output,name+'.metrics.json');fs.writeFileSync(snapshot,JSON.stringify(n.state));fs.writeFileSync(metrics,JSON.stringify(n.metrics));
  const c=call(cli,['--state',snapshot,'display','--cols',String(cols),'--rows',String(rows),'--metrics',metrics,'--json'],name+'-cli');assert.deepEqual(c.answer,n.frame);
  const w=await page.evaluate(async({state,metrics,cols,rows})=>{const bytes=Uint8Array.from(atob(document.getElementById('model-wasm').textContent.trim()),c=>c.charCodeAt(0));const module=await WebAssembly.compile(bytes);if(WebAssembly.Module.imports(module).length)throw Error('external Wasm imports');const e=(await WebAssembly.instantiate(module,{})).exports;const payload=new TextEncoder().encode(JSON.stringify({action:'query',state,query:{op:'display.show',cols,rows,metrics}}));e.monolex_model_input_reset();for(const b of payload)e.monolex_model_input_push(b);const size=e.monolex_model_execute();const result=new Uint8Array(size);for(let i=0;i<size;i++)result[i]=e.monolex_model_output_byte(i);return JSON.parse(new TextDecoder().decode(result));},{state:n.state,metrics:n.metrics,cols,rows});
  assert.equal(w.outcome,'ok');assert.deepEqual(w.answer,n.frame);fs.writeFileSync(path.join(output,name+'-wasm.json'),JSON.stringify(w,null,2));report.cases.push({name,cols,rows,outcome:'passed',measurements:'actual OX workzone measurements',frame_equal:true});
 }
 assert.deepEqual(report.requests,[]);assert.deepEqual(report.errors,[]);report.outcome='passed';
})().catch(error=>{report.outcome='failed';report.failure=error.stack;process.exitCode=1;}).finally(async()=>{if(browser)await browser.close();fs.writeFileSync(path.join(output,'result.json'),JSON.stringify(report,null,2)+'\n');console.log(JSON.stringify({outcome:report.outcome,passed:report.cases.length,failure:report.failure}));});
