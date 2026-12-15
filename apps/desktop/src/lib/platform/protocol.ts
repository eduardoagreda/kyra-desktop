// Wire shapes of the daemon protocol as serde emits them (externally tagged enums, base64 bytes).

export type SessionStatus = "Running" | { Exited: { code: number | null } };

export type SessionInfo = {
  id: string;
  command: string[];
  cwd: string;
  created_at: string;
  status: SessionStatus;
};

export type SpawnSpec = {
  command: string[];
  cwd: string;
  env: Record<string, string>;
  cols: number;
  rows: number;
};

export type WireMessage =
  | { Replay: { id: string; data: string } }
  | { ReplayEnd: { id: string } }
  | { Output: { id: string; data: string } }
  | { Exited: { id: string; code: number | null } }
  | { Error: { code: string; message: string } }
  | { Created: SessionInfo }
  | { Sessions: SessionInfo[] }
  | "Ok";

export type AttachEvent =
  | { event: "Message"; data: WireMessage }
  | { event: "Ended"; data: { reason: string } };

export type Defaults = { shell: string; home: string };
