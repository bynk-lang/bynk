import { NAME } from "./stations.js";

export class LocalStation {
  async name(): Promise<string> {
    return NAME;
  }
}
