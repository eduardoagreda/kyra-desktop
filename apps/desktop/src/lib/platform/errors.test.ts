import { describe, expect, it } from "vitest";
import { CommandFailed, CommandRefused, commandError } from "./errors";

describe("commandError", () => {
  it("a refusal keeps its code and only the human message", () => {
    const error = commandError("session_create", { code: "bad_cwd", message: "Folder not found: /Users/x/aj" });
    expect(error).toBeInstanceOf(CommandRefused);
    expect((error as CommandRefused).code).toBe("bad_cwd");
    expect(error.message).toBe("Folder not found: /Users/x/aj");
  });

  it("a plain string stays a CommandFailed with the command in front, as before", () => {
    const error = commandError("session_list", "reading the reply: socket closed");
    expect(error).toBeInstanceOf(CommandFailed);
    expect(error.message).toBe("session_list: reading the reply: socket closed");
  });

  it("an object without a string code and message is not a refusal", () => {
    const error = commandError("session_list", { code: 3 });
    expect(error).toBeInstanceOf(CommandFailed);
    expect(error.message).toBe("session_list: [object Object]");
  });
});
