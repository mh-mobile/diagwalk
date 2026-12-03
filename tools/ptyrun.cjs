// 本物の pty で動かし、届いた順のバイト列を、時刻つきで残す（pty は macOS の script(1) に借りる）。
// node ptyrun.cjs out.json TERM cols rows keys(JSON: [[秒, 文字]...]) 合計秒 -- cmd...
const { spawn } = require('child_process');
const fs = require('fs');
const [out, term, cols, rows, keysJson, total, dashes, ...cmd] = process.argv.slice(2);
if (dashes !== '--' || !cmd.length) { console.error('usage: ptyrun.cjs out.json TERM cols rows keys secs -- cmd...'); process.exit(2); }
const q = (s) => `'${s.replace(/'/g, `'\\''`)}'`;
// node の pipe はソケットで script が受けつけないので、cat で本物の pipe にする
// When the program exits, cat would keep sh waiting until the time is up: kill the group (sh, cat) then
const inner = `stty cols ${+cols} rows ${+rows}; sleep .2; exec ${cmd.map(q).join(' ')}`;
const p = spawn('sh', ['-c', `cat | { script -q /dev/null sh -c ${q(inner)}; kill 0; }`], {
  env: { ...process.env, TERM: term, LANG: process.env.LANG || 'ja_JP.UTF-8', COLORTERM: 'truecolor' }, // LANG を渡せば、その言葉で
  stdio: ['pipe', 'pipe', 'inherit'],
  detached: true, // 終わるとき、script と中身もまとめて止める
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
