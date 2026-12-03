// Runs in a real pty and records the bytes in the order they arrive, with times (the pty is borrowed from macOS script(1)).
// node ptyrun.cjs out.json TERM cols rows keys(JSON: [[secs, text]...]) total-secs -- cmd...
const { spawn } = require('child_process');
const fs = require('fs');
const [out, term, cols, rows, keysJson, total, dashes, ...cmd] = process.argv.slice(2);
if (dashes !== '--' || !cmd.length) { console.error('usage: ptyrun.cjs out.json TERM cols rows keys secs -- cmd...'); process.exit(2); }
const q = (s) => `'${s.replace(/'/g, `'\\''`)}'`;
// Node's pipe is a socket, which script doesn't accept, so cat turns it into a real pipe
// When the program exits, cat would keep sh waiting until the time is up, so kill the group (sh, cat) then
const inner = `stty cols ${+cols} rows ${+rows}; sleep .2; exec ${cmd.map(q).join(' ')}`;
const p = spawn('sh', ['-c', `cat | { script -q /dev/null sh -c ${q(inner)}; kill 0; }`], {
  env: { ...process.env, TERM: term, LANG: process.env.LANG || 'ja_JP.UTF-8', COLORTERM: 'truecolor' }, // pass LANG to get that language
  stdio: ['pipe', 'pipe', 'inherit'],
  detached: true, // on exit, stop script and what runs in it together
});
p.stdin.on('error', () => {}); // keys sent after the program exited
const t0 = Date.now(), log = [];
const now = () => Math.round(Date.now() - t0) / 1000;
p.stdout.on('data', (d) => {
  if (d.includes('\x1b[6n')) p.stdin.write('\x1b[1;2R');
  log.push([now(), d.toString('base64')]);
});
for (const [at, text] of JSON.parse(keysJson)) setTimeout(() => p.stdin.write(text), at * 1000);
const end = () => {
  try { process.kill(-p.pid, 'SIGKILL'); } catch {}
  fs.writeFileSync(out, JSON.stringify({ cols: +cols, rows: +rows, log }));
  console.log(log.length, log.reduce((n, [, b]) => n + Buffer.from(b, 'base64').length, 0), 'bytes');
  process.exit(0);
};
setTimeout(end, total * 1000);
p.on('exit', () => setTimeout(end, 50));
