// shotpty.cjs log.json prefix t1,t2,...  → feeds xterm.js up to each time and saves an image
// Needs, installed at the repository root and run from there (node_modules/... is read from the current directory):
//   npm i --no-save playwright @xterm/xterm @xterm/addon-unicode11 && npx playwright install chromium
//   node tools/shotpty.cjs out.json shot 1,2.5
const {chromium}=require('playwright'),fs=require('fs');const [,,L,P,T]=process.argv;const d=JSON.parse(fs.readFileSync(L));(async()=>{const b=await chromium.launch();const p=await b.newPage({viewport:{width:Math.ceil(d.cols*7.3)+30,height:d.rows*15+30}});
await p.setContent('<body style="margin:8px;background:#567"><div id=t></div>');await p.addStyleTag({path:'node_modules/@xterm/xterm/css/xterm.css'});await p.addScriptTag({path:'node_modules/@xterm/xterm/lib/xterm.js'});await p.addScriptTag({path:'node_modules/@xterm/addon-unicode11/lib/addon-unicode11.js'});
await p.evaluate(d=>{window.term=new Terminal({cols:d.cols,rows:d.rows,fontSize:12,allowProposedApi:true,fontFamily:'Menlo, "Osaka-Mono", "Hiragino Sans", monospace',theme:{background:'#334155'}});term.loadAddon(new Unicode11Addon.Unicode11Addon());term.unicode.activeVersion='11';term.open(document.getElementById('t'))},d);
let i=0,n=0;for(const t of T.split(',').map(Number)){while(i<d.log.length&&d.log[i][0]<=t){await p.evaluate(s=>new Promise(r=>term.write(Uint8Array.from(atob(s),c=>c.charCodeAt(0)),r)),d.log[i][1]);i++}await p.waitForTimeout(150);await p.screenshot({path:P+(n++)+'.png'})}await b.close()})()
