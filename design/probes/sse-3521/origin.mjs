// A local Node SSE origin: writes the same chunk shapes with real socket writes, and reports socket closes.
import http from "node:http";
let opened = 0, closedEarly = 0, finished = 0;
http.createServer((req, res) => {
  const u = new URL(req.url, "http://x");
  if (u.pathname === "/stats") { res.end(JSON.stringify({ opened, closedEarly, finished })); return; }
  if (u.searchParams.get("mode") === "bytes") { // a multi-byte char cut across writes; CR then LF in separate writes
    res.writeHead(200, { "content-type": "text/event-stream" }); res.socket.setNoDelay(true);
    const w = [[..."data: ".split("").map(c => c.charCodeAt(0)), 0xe2], [0x82, 0xac, 13], [10, 13], [10]];
    w.forEach((b, k) => setTimeout(() => { res.write(Buffer.from(b)); if (k === w.length - 1) res.end(); }, 15 * k));
    return;
  }
  opened++;
  res.writeHead(200, { "content-type": "text/event-stream" });
  res.socket.setNoDelay(true);
  const n = Number(u.searchParams.get("n") ?? 1000);
  let i = 0, done = false;
  res.on("close", () => { if (!done) closedEarly++; });
  const t = setInterval(() => {
    if (i >= n) { done = true; finished++; clearInterval(t); res.end(); return; }
    if (res.destroyed) { clearInterval(t); return; }
    // three events in ONE write (coalescing), then one event split into two writes
    res.write(`id: ${i}\ndata: a${i}\n\nid: ${i+1}\ndata: b${i}\n\nid: ${i+2}\ndata: c${i}\n\n`);
    const k = i; res.write(`data: split`); setTimeout(() => res.write(`ted${k}\n\n`), 5);
    i += 3;
  }, 20);
}).listen(8801, () => console.log("origin on 8801"));
