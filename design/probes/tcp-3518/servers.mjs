// Local test servers for the #3518 slice-0 probes. Node only, no network beyond loopback.
// 7001 echo, 7002 sends "hel" "lo " "wor" "ld\r\n" in separate writes 50 ms apart, 7003 reset-after-hello,
// 7004 STARTTLS-ish (plaintext greeting, then upgrades to TLS with a self-signed cert), 7005 accept+close, 127.0.0.1:25 and [::1]:7001 echo (so a refusal there is policy, not a closed port).
// Server-side log lines are prefixed `srv:` so run.sh output shows what actually arrived.
import net from 'node:net'; import tls from 'node:tls'; import fs from 'node:fs';
const key = fs.readFileSync(new URL('./key.pem', import.meta.url)), cert = fs.readFileSync(new URL('./cert.pem', import.meta.url));
net.createServer(s => { s.on('data', d => s.write(d)); s.on('error',()=>{}); }).listen(7001, '127.0.0.1');
net.createServer(s => { let i=0; const t=setInterval(()=>{ s.write(['hel','lo ','wor','ld\r\n'][i++]||''); if(i>3){clearInterval(t);s.end();} },50); s.on('error',()=>{}); }).listen(7002,'127.0.0.1');
net.createServer(s => { s.write('hello\r\n'); setTimeout(()=>s.resetAndDestroy(),100); s.on('error',()=>{}); }).listen(7003,'127.0.0.1');
net.createServer(s => { s.write('220 ready\r\n'); s.once('data', d => { if(!/^STARTTLS/.test(d.toString())) return s.destroy();
  s.write('220 go\r\n'); const t = new tls.TLSSocket(s,{isServer:true,key,cert}); t.on('data',x=>t.write('secure:'+x)); t.on('error',e=>console.log('srv tls err',e.code)); }); s.on('error',()=>{}); }).listen(7004,'127.0.0.1');
net.createServer(s => s.end()).listen(7005,'127.0.0.1');
net.createServer(s => { s.on('data', d => s.write(d)); s.on('error',()=>{}); }).on('error', e => console.log('srv: no :25 listener:', e.code)).listen(25, '127.0.0.1');
net.createServer(s => { s.on('data', d => s.write(d)); s.on('error',()=>{}); }).on('error', e => console.log('srv: no [::1] listener:', e.code)).listen(7001, '::1');
// 7006: like 7004 but never speaks TLS; it only logs the first bytes the client sends after STARTTLS.
net.createServer(s => { s.write('220 ready\r\n'); let st = 0; s.on('data', d => { if (st++ === 0) s.write('220 go\r\n'); else console.log('srv: 7006 first bytes after STARTTLS:', d[0], d[1], d[2], '(22 3 = TLS handshake record)'); }); s.on('error', () => {}); }).listen(7006, '127.0.0.1');
console.log('servers up');
