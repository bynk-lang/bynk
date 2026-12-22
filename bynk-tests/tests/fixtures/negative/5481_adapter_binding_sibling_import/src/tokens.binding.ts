// A sibling file is not copied to the output, so this import would find nothing.
import { PREFIX } from "./data.js";
import type { Mint } from "./tokens.js";

export class PrefixMint implements Mint {
  async mint(subject: string): globalThis.Promise<string> {
    return PREFIX + subject;
  }
}
