// The path of a SOL: opening a document whose name has a SOL number takes the review to the code of that SOL, in the
// lane's repo or another one, while the document stays read from where it was. The backend is injected, so every
// order of answers is testable.

import type { Repo, Sol, SolRepo } from "../../platform/review";

export type SolBackend = { sol(roots: string[], path: string | null): Promise<Sol> };
export type SolHooks = {
  /** Review `root`, a checkout of `repo`; the terminal does not move. */
  go(laneId: string, repo: Repo, root: string): void;
  /** What `of` or `docRootOf` say changed. */
  changed(): void;
};

/** What the left column shows of a lane's SOL. */
export type SolOfLane = { sol: string; code: SolRepo[] };

type Known = {
  sol: SolOfLane;
  /** Where the documents are read while it lasts; null: from the code, as without a SOL. */
  docRoot: string | null;
  /** The code checkout a look was about; null for an opened document, which a look never replaces. */
  lookedAt: string | null;
};

export function createSolPath(backend: SolBackend, hooks: SolHooks) {
  const known = new Map<string, Known>();
  /** By lane, the last question: an answer to an earlier one is late. */
  const asked = new Map<string, number>();
  let questions = 0;

  async function ask(laneId: string, roots: string[], path: string | null): Promise<Sol | null> {
    const question = ++questions;
    asked.set(laneId, question);
    let sol: Sol;
    try {
      sol = await backend.sol(roots, path);
    } catch (error) {
      console.error("review_sol failed", error);
      return null;
    }
    return asked.get(laneId) === question ? sol : null;
  }

  /** By lane, the code checkout the last look was about: the same one is not asked about again. */
  const looked = new Map<string, string>();
  /** Lanes with a document still being asked about: a look then would cancel the jump the answer makes. */
  const opening = new Map<string, number>();
  const docRootOf = (laneId: string, root: string): string => known.get(laneId)?.docRoot ?? root;
  const named = (sol: Sol): SolOfLane => ({ sol: sol.sols.map((n) => `SOL-${n}`).join(" · "), code: sol.code });

  return {
    /**
     * The author opened `path` in a lane whose terminal is in `terminalRoot` and whose code is `codeRoot`. If it is a
     * document of a SOL with code somewhere, the review goes to that code unless it is there already, and the documents
     * stay read from where this one was.
     */
    async opened(laneId: string, terminalRoot: string, codeRoot: string, path: string) {
      const docRoot = docRootOf(laneId, codeRoot);
      opening.set(laneId, (opening.get(laneId) ?? 0) + 1);
      let sol: Sol | null;
      try {
        sol = await ask(laneId, [terminalRoot, codeRoot], path);
      } finally {
        const left = (opening.get(laneId) ?? 1) - 1;
        if (left > 0) opening.set(laneId, left);
        else opening.delete(laneId);
      }
      if (!sol || sol.sols.length === 0 || sol.code.length === 0) return;
      known.set(laneId, { sol: named(sol), docRoot, lookedAt: null });
      hooks.changed();
      const there = sol.code.some((code) => code.checkout.root === codeRoot);
      if (!there) hooks.go(laneId, sol.code[0].repo, sol.code[0].checkout.root);
    },

    /** The lane reviews `codeRoot`: unless a document of a SOL was opened, where the code of its own SOL is. */
    async look(laneId: string, terminalRoot: string, codeRoot: string) {
      if (opening.has(laneId) || known.get(laneId)?.lookedAt === null || looked.get(laneId) === codeRoot) return;
      looked.set(laneId, codeRoot);
      const sol = await ask(laneId, [terminalRoot, codeRoot], null);
      if (!sol) return;
      if (sol.sols.length === 0 || sol.code.length === 0) {
        if (known.delete(laneId)) hooks.changed();
        return;
      }
      known.set(laneId, { sol: named(sol), docRoot: null, lookedAt: codeRoot });
      hooks.changed();
    },

    /** Where the documents of `laneId` are read when its code is `root`. */
    docRootOf,

    of(laneId: string): SolOfLane | null {
      return known.get(laneId)?.sol ?? null;
    },

    /** The author followed the terminal again. */
    leave(laneId: string) {
      asked.delete(laneId);
      looked.delete(laneId);
      if (known.delete(laneId)) hooks.changed();
    },
  };
}
