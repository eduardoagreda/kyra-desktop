// For tests: Node has no `Worker`. This one runs the real tokenizer, and messages are copied as a browser does it.

import { createTokenizer, type Request } from "./tokenizer";

export class FakeWorker {
  static started: FakeWorker[] = [];
  onmessage: ((event: { data: unknown }) => void) | null = null;
  onerror: ((event: { message: string }) => void) | null = null;
  terminated = false;
  requests: Request[] = [];
  private handle = createTokenizer((answer) => {
    if (!this.terminated) this.onmessage?.({ data: structuredClone(answer) });
  });

  constructor() {
    FakeWorker.started.push(this);
  }
  postMessage(request: Request) {
    this.requests.push(request);
    void this.handle(structuredClone(request));
  }
  terminate() {
    this.terminated = true;
  }
}
