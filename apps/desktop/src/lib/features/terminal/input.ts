// Keystrokes to PTY bytes. Nothing is normalized, trimmed or intercepted on the way.

/** xterm's `onData`: a string of UTF-16 text, sent as its UTF-8 bytes. */
export function encodeInput(data: string): Uint8Array {
  return new TextEncoder().encode(data);
}

/** xterm's `onBinary`: each char is one raw byte (legacy mouse reports), so no UTF-8 expansion. */
export function encodeBinary(data: string): Uint8Array {
  return Uint8Array.from(data, (char) => char.charCodeAt(0));
}

/**
 * Holds input back while a replay is being drawn. Replayed scrollback can carry terminal queries
 * (cursor position, device attributes) that xterm answers through `onData`; those answers are stale
 * and must not reach the PTY. Keystrokes typed before the gate opens are dropped too.
 */
export function createInputGate<T>(send: (data: T) => void) {
  let open = false;
  return {
    open: () => void (open = true),
    close: () => void (open = false),
    forward: (data: T) => {
      if (open) send(data);
    },
  };
}
