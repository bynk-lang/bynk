import type { Echo } from "./jsonld.js";
import { Ok, type Result } from "./runtime.js";

export class PlainEcho implements Echo {
  async echo(s: string): Promise<Result<string, string>> {
    return Ok(s);
  }
}
