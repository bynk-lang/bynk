const dec = new TextDecoder();
let viaCount = 0;
export default {
  async fetch(req, env) {
    const url = new URL(req.url);
    const O = "http://127.0.0.1:8801/";
    if (url.pathname === "/chunks") {
      const r = await fetch(O + "?n=6"); const rd = r.body.getReader(); const out = []; const t0 = Date.now();
      for (;;) { const { done, value } = await rd.read(); if (done) break; out.push({ t: Date.now() - t0, n: value.length, text: dec.decode(value) }); }
      return Response.json({ count: out.length, chunks: out });
    }
    if (url.pathname === "/bytes") {
      const r = await fetch(O + "?mode=bytes"); const rd = r.body.getReader(); const out = [];
      for (;;) { const { done, value } = await rd.read(); if (done) break; out.push(Array.from(value)); }
      return Response.json(out);
    }
    if (url.pathname === "/cancel") {
      const s0 = await (await fetch(O + "stats")).json();
      const r = await fetch(O + "?n=100000"); const rd = r.body.getReader(); await rd.read(); await rd.read(); await rd.cancel("stop");
      await new Promise(r => setTimeout(r, 400));
      const s1 = await (await fetch(O + "stats")).json();
      return Response.json({ before: s0, after: s1 });
    }
    if (url.pathname === "/unread") { // drop the body unread, no cancel
      const s0 = await (await fetch(O + "stats")).json();
      const r = await fetch(O + "?n=100000"); /* body never touched */
      await new Promise(r => setTimeout(r, 400));
      const s1 = await (await fetch(O + "stats")).json();
      return Response.json({ status: r.status, before: s0, after: s1 });
    }
    if (url.pathname === "/es") {
      const res = {};
      const run = (label, opts) => new Promise(resolve => {
        const g = []; let es;
        try { es = new EventSource(O + "?n=6", opts); } catch (e) { resolve({ threw: String(e) }); return; }
        const t = setTimeout(() => { es.close(); resolve({ timedOut: true, g }); }, 3000);
        es.onmessage = e => { g.push({ d: e.data, id: e.lastEventId }); if (g.length >= 4) { clearTimeout(t); es.close(); resolve({ g }); } };
        es.onerror = e => { clearTimeout(t); es.close(); resolve({ error: e.type, g }); };
      });
      res.plain = await run("plain");
      res.fetcherBinding = await run("fetcher", { fetcher: env.SELF }); res.viaCount = viaCount;
      // headers/method: not accepted by EventSourceInit
      try { const es = new EventSource(O, { headers: { authorization: "x" } }); res.headersOpt = "accepted silently"; es.close(); } catch (e) { res.headersOpt = String(e); }
      return Response.json(res);
    }
    if (url.pathname === "/from") { // class method EventSource.from(ReadableStream) over a POST fetch with a header
      const r = await fetch(O + "?n=6", { method: "POST", headers: { authorization: "Bearer x" }, body: "{}" });
      const es = EventSource.from(r.body);
      const g = await new Promise(resolve => { const g = []; const t = setTimeout(() => { es.close(); resolve({ timedOut: 1, g }); }, 3000); es.onmessage = e => { g.push(e.data); if (g.length >= 4) { clearTimeout(t); es.close(); resolve({ g }); } }; es.onerror = e => { clearTimeout(t); resolve({ err: e.type, g }); }; });
      return Response.json(g);
    }
    if (url.hostname === "127.0.0.1" && req.headers.get("x-via") === null) { const h = new Headers(req.headers); h.set("x-via", "fetcher"); viaCount++; return fetch(new Request(req, { headers: h })); }
    return new Response("self");
  },
};
