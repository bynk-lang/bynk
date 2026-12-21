import type { Shout } from "./plain.js";
import { Ok, type Result } from "./runtime.js";

export class LoudShout implements Shout {
  async shout(s: string): Promise<Result<string, string>> {
    return Ok(s.toUpperCase());
  }
}
