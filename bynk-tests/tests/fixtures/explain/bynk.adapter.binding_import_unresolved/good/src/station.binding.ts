const NAME = "Kew";

export class LocalStation {
  async name(): Promise<string> {
    return NAME;
  }
}
