// Keystrokes to PTY bytes. Nothing is normalized, trimmed or intercepted on the way.

/** xterm's `onData`: a string of UTF-16 text, sent as its UTF-8 bytes. */
export function encodeInput(data: string): Uint8Array {
  return new TextEncoder().encode(data);
}

/** xterm's `onBinary`: each char is one raw byte (legacy mouse reports), so no UTF-8 expansion. */
export function encodeBinary(data: string): Uint8Array {
  return Uint8Array.from(data, (char) => char.charCodeAt(0));
}
