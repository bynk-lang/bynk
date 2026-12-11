// Local test servers for the #3518 slice-0 probes. Node only, no network beyond loopback.
// 7001 echo (one-byte-at-a-time optional), 7002 sends "a" "b" "c" in separate writes, 7003 reset-after-hello,
// 7004 STARTTLS-ish (plaintext greeting, then upgrades to TLS with a self-signed cert), 7005 accept+close.
import net from 'node:net'; import tls from 'node:tls'; import fs from 'node:fs';
const key = fs.readFileSync(new URL('./key.pem', import.meta.url)), cert = fs.readFileSync(new URL('./cert.pem', import.meta.url));
net.createServer(s => { s.on('data', d => s.write(d)); s.on('error',()=>{}); }).listen(7001, '127.0.0.1');
net.createServer(s => { let i=0; const t=setInterval(()=>{ s.write(['hel','lo ','wor','ld\r\n'][i++]||''); if(i>3){clearInterval(t);s.end();} },50); s.on('error',()=>{}); }).listen(7002,'127.0.0.1');
net.createServer(s => { s.write('hello\r\n'); setTimeout(()=>s.resetAndDestroy(),100); s.on('error',()=>{}); }).listen(7003,'127.0.0.1');
net.createServer(s => { s.write('220 ready\r\n'); s.once('data', d => { if(!/^STARTTLS/.test(d.toString())) return s.destroy();
  s.write('220 go\r\n'); const t = new tls.TLSSocket(s,{isServer:true,key,cert}); t.on('data',x=>t.write('secure:'+x)); t.on('error',e=>console.log('srv tls err',e.code)); }); s.on('error',()=>{}); }).listen(7004,'127.0.0.1');
net.createServer(s => s.end()).listen(7005,'127.0.0.1');
console.log('servers up');
