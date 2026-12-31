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
 * and must not reach the PTY. xterm cannot tell them from keystrokes, so keystrokes typed while the
 * gate is closed are dropped too; the view shows "Restoring…" for that whole window.
 * What `always` says yes to goes through a closed gate.
 * `seal` closes it for good once the session has exited: nothing typed reaches the daemon again.
 */
export function createInputGate<T>(send: (data: T) => void, always: (data: T) => boolean = () => false) {
  let open = false;
  let sealed = false;
  return {
    open: () => void (open = !sealed),
    close: () => void (open = false),
    seal: () => void (sealed = true, open = false),
    sealed: () => sealed,
    forward: (data: T) => {
      if (open || (!sealed && always(data))) send(data);
    },
  };
}

/**
 * Ctrl+C alone, which no answer of xterm is. A program that prints without pause keeps the gate closed: each replay is
 * late before it is drawn, and this key is what stops the program.
 */
export const isInterrupt = (bytes: Uint8Array) => bytes.length === 1 && bytes[0] === 0x03;

/** Sends inputs strictly one after another, in call order; a failure is reported and the queue goes on. */
export function createInputQueue<T>(send: (data: T) => Promise<void>, onError: (error: unknown) => void) {
  let tail: Promise<void> = Promise.resolve();
  return (data: T) => {
    tail = tail.then(() => send(data)).catch(onError);
  };
}
