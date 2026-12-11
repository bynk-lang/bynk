import { connect } from 'cloudflare:sockets';
const dec = new TextDecoder(), enc = new TextEncoder();
const settle = p => p.then(v => ({ ok: v }), e => ({ err: String(e), name: e?.name, msg: e?.message }));
async function readAll(sock, ms = 1500) {
  const chunks = [], r = sock.readable.getReader(); const t = Date.now();
  try { while (Date.now() - t < ms) { const x = await Promise.race([r.read(), new Promise(res => setTimeout(() => res({ timeout: 1 }), 400))]);
    if (x.timeout) break; if (x.done) { chunks.push('<EOF>'); break; } chunks.push(dec.decode(x.value)); } }
  catch (e) { chunks.push('<readErr ' + e + '>'); } return chunks; }
const probes = {
  async loopback() { const s = connect('127.0.0.1:7001'); const opened = await settle(s.opened);
    const w = s.writable.getWriter(); await w.write(enc.encode('ping\r\n')); const got = await readAll(s, 600); s.close(); return { opened, got }; },
  async localhost() { const s = connect({ hostname: 'localhost', port: 7001 }); return { opened: await settle(s.opened), closed: await settle(Promise.race([s.closed, new Promise(r=>setTimeout(()=>r('still-open'),800))])) }; },
  async refused() { const s = connect('127.0.0.1:7999'); const opened = await settle(s.opened);
    const closed = await settle(Promise.race([s.closed, new Promise(r => setTimeout(() => r('pending-after-1s'), 1000))]));
    const got = await readAll(s, 600); return { opened, closed, got }; },
  async chunks() { const s = connect('127.0.0.1:7002'); await s.opened; return { chunks: await readAll(s, 1500), closed: await settle(Promise.race([s.closed, new Promise(r=>setTimeout(()=>r('pending'),500))])) }; },
  async reset() { const s = connect('127.0.0.1:7003'); await s.opened; const got = await readAll(s, 1500);
    return { got, closed: await settle(Promise.race([s.closed, new Promise(r => setTimeout(() => r('pending'), 800))])) }; },
  async acceptClose() { const s = connect('127.0.0.1:7005'); await s.opened; const got = await readAll(s, 800);
    const w = s.writable.getWriter(); const wr = await settle(w.write(enc.encode('x')).then(()=>w.write(enc.encode('y'))));
    return { got, writeAfterEof: wr, closed: await settle(Promise.race([s.closed, new Promise(r=>setTimeout(()=>r('pending'),800))])) }; },
  async starttls() { const s = connect('127.0.0.1:7004', { secureTransport: 'starttls' }); await s.opened;
    const r = s.readable.getReader(), w = s.writable.getWriter(); const g = dec.decode((await r.read()).value);
    await w.write(enc.encode('STARTTLS\r\n')); const g2 = dec.decode((await r.read()).value); r.releaseLock(); w.releaseLock();
    const s2 = s.startTls(); const opened = await settle(s2.opened);
    const w2 = s2.writable.getWriter(); const wr = await settle(w2.write(enc.encode('hi')));
    const got = await readAll(s2, 1500); return { g, g2, opened, wr, got, origClosed: await settle(Promise.race([s.closed, new Promise(r=>setTimeout(()=>r('pending'),500))])) }; },
  async starttlsSniff() { const s = connect('127.0.0.1:7006', { secureTransport: 'starttls' }); await s.opened;
    const r = s.readable.getReader(), w = s.writable.getWriter(); await r.read(); await w.write(enc.encode('STARTTLS\r\n')); await r.read(); r.releaseLock(); w.releaseLock();
    const s2 = s.startTls(); return { opened: await settle(Promise.race([s2.opened, new Promise(r => setTimeout(() => r('pending-after-1s'), 1000))])) }; },
  async starttlsUnsupported() { const s = connect('127.0.0.1:7001'); try { s.startTls(); return 'no throw'; } catch (e) { return { err: String(e) }; } },
  async tlsOn() { const s = connect('127.0.0.1:7004', { secureTransport: 'on' }); return { opened: await settle(s.opened), closed: await settle(Promise.race([s.closed, new Promise(r=>setTimeout(()=>r('pending'),1000))])) }; },
  async disallowed() { const out = {}; for (const a of ['10.0.0.1:80', '192.168.1.1:80', '169.254.169.254:80', '[::1]:7001', '127.0.0.1:25', 'localhost:25']) {
      try { const s = connect(a); out[a] = { opened: await settle(s.opened), closed: await settle(Promise.race([s.closed, new Promise(r=>setTimeout(()=>r('pending'),700))])) }; } catch (e) { out[a] = { thrownSync: String(e) }; } } return out; },
  async privateName() { const out = {}; for (const h of ['localtest.me', 'nip.io', '127.0.0.1.nip.io', 'localhost.localdomain']) {
      try { const s = connect({ hostname: h, port: 7001 }); out[h] = { opened: await settle(s.opened) }; } catch (e) { out[h] = { thrownSync: String(e) }; } } return out; },
  async badAddr() { const out = {}; for (const a of ['nohostport', 'host:99999', 'host:0']) { try { const s = connect(a); out[a] = { opened: await settle(s.opened) }; } catch (e) { out[a] = { thrownSync: String(e) }; } } return out; },
};
export default { async fetch(req) { const n = new URL(req.url).pathname.slice(1);
  if (!probes[n]) return new Response(Object.keys(probes).join('\n'));
  try { return Response.json(await probes[n](), null, 2); } catch (e) { return Response.json({ threw: String(e) }); } } };
