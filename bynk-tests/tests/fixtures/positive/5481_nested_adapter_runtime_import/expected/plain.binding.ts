import type { Shout } from "./plain.js";
import { Ok, type Result } from "./__bynk_runtime/result.js";

export class LoudShout implements Shout {
  async shout(s: string): Promise<Result<string, string>> {
    return Ok(s.toUpperCase());
  }
}
