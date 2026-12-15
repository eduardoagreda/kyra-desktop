// Errors a backend command can end in. No Tauri import, so features can recognise them in tests.

/** A command the backend rejected; `detail` is the full cause chain it returned. */
export class CommandFailed extends Error {
  constructor(
    readonly command: string,
    readonly detail: string,
  ) {
    super(`${command}: ${detail}`);
    this.name = "CommandFailed";
  }
}

/** A refusal meant for the user as is (e.g. `bad_cwd`): `message` is the human text, nothing around it. */
export class CommandRefused extends Error {
  constructor(
    readonly command: string,
    readonly code: string,
    message: string,
  ) {
    super(message);
    this.name = "CommandRefused";
  }
}

const isRefusal = (error: unknown): error is { code: string; message: string } =>
  typeof error === "object" &&
  error !== null &&
  typeof (error as { code?: unknown }).code === "string" &&
  typeof (error as { message?: unknown }).message === "string";

/** Maps what `invoke` rejected with: `{ code, message }` is a refusal, anything else a failure. */
export function commandError(command: string, error: unknown): Error {
  if (isRefusal(error)) return new CommandRefused(command, error.code, error.message);
  return new CommandFailed(command, typeof error === "string" ? error : String(error));
}
