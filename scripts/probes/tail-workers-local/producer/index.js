export default {
  async fetch(request, env, ctx) {
    const u = new URL(request.url);
    console.log("hello from producer", { a: 1 });
    console.warn("a warning");
    console.error(new Error("logged error"));
    if (u.pathname === "/throw") throw new Error("boom");
    if (u.pathname === "/reject") { ctx.waitUntil(Promise.reject(new Error("waituntil failure"))); }
    if (u.pathname === "/catch") { try { throw new Error("handled"); } catch (e) { console.error("handled: " + e.message); } }
    return new Response("ok " + u.pathname + u.search, { status: u.pathname === "/teapot" ? 418 : 200 });
  },
  async scheduled(event, env, ctx) { console.log("cron tick", event.cron); },
};
