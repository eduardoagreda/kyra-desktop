import { createTokenizer } from "./tokenizer";

const handle = createTokenizer((answer) => self.postMessage(answer));
self.onmessage = ({ data }) => void handle(data);
