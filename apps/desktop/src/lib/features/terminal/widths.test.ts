import { Terminal } from "@xterm/headless";
import { describe, expect, it } from "vitest";
import { useShellWidths, WIDTH_OPTIONS } from "./widths";

/** Where the cursor ends after writing `text` on a fresh line, in cells. */
async function cellsOf(text: string): Promise<number> {
  const term = new Terminal({ cols: 40, rows: 2, ...WIDTH_OPTIONS });
  useShellWidths(term as never);
  await new Promise<void>((done) => term.write(text, done));
  const x = term.buffer.active.cursorX;
  term.dispose();
  return x;
}

describe("character widths", () => {
  it("an emoji takes two cells, as the shell counts it", async () => {
    expect(await cellsOf("😂😂😂")).toBe(6);
  });

  it("an emoji newer than Unicode 11 takes two cells too", async () => {
    expect(await cellsOf("🫡🥲🪿")).toBe(6);
  });

  it("a flag, a sign made an emoji and a joined one stay as the shell counts them", async () => {
    expect(await cellsOf("🇲🇽")).toBe(2);
    expect(await cellsOf("⚠️")).toBe(1);
    expect(await cellsOf("👩‍💻")).toBe(4);
  });

  it("plain and accented letters still take one cell each", async () => {
    expect(await cellsOf("cómo estás")).toBe(10);
  });
});
