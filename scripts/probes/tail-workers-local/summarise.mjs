// Prints the shape of each TailItem in a file of `TAIL_EVENT <json array>` lines.
import { readFileSync } from "node:fs";

const lines = readFileSync(process.argv[2], "utf8").split("\n").filter((l) => l.includes("TAIL_EVENT "));
console.log(`${lines.length} tail batch(es) received`);
for (const line of lines) {
  const batch = JSON.parse(line.slice(line.indexOf("TAIL_EVENT ") + "TAIL_EVENT ".length));
  for (const item of batch) {
    const ev = item.event;
    const req = ev && ev.request;
    console.log(
      JSON.stringify({
        itemKeys: Object.keys(item),
        outcome: item.outcome,
        scriptName: item.scriptName,
        eventKeys: ev ? Object.keys(ev) : null,
        url: req ? req.url : undefined,
        status: ev && ev.response ? ev.response.status : undefined,
        redactedHeaders: req ? Object.entries(req.headers).filter(([, v]) => v === "REDACTED").map(([k]) => k) : undefined,
        cfFields: req && req.cf ? Object.keys(req.cf).length : undefined,
        exceptions: item.exceptions.map((e) => ({ keys: Object.keys(e), name: e.name, message: e.message })),
        logs: item.logs.map((l) => [l.level, l.message]),
        truncated: item.truncated,
      }),
    );
  }
}
