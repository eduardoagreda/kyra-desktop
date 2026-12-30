// What a lane shows besides its terminal: the code of a checkout and a document. Its icons say it in the list.

import type { SolRepo } from "../../platform/review";
import { repoColor } from "../../platform/theme";

/** `code`: the repo whose code the review shows, in that repo's color when a SOL has code in several. */
export type LaneShow = { code: { name: string; color: string | null } | null; doc: boolean };

type Reviewed = { open: boolean; root: string | null; changes: { files: unknown[] } | null; doc: unknown; loose?: unknown };

const baseName = (path: string) => path.split("/").filter(Boolean).at(-1) ?? path;

/** `repo`: the name of the repo the lane reviews; `sol`: where the code of the lane's SOL is, if it has one. */
export function laneShow(review: Reviewed | undefined, repo: string | null, sol: { code: SolRepo[] } | null): LaneShow {
  if (!review?.open) return { code: null, doc: false };
  const doc = review.doc !== null || !!review.loose;
  const { root, changes } = review;
  if (root === null || !changes || changes.files.length === 0) return { code: null, doc };
  const index = sol?.code.findIndex((code) => code.checkout.root === root) ?? -1;
  if (sol && index >= 0) {
    const color = sol.code.length > 1 ? repoColor(index) : null;
    return { code: { name: baseName(sol.code[index].repo.mainRoot), color }, doc };
  }
  return { code: { name: repo ?? baseName(root), color: null }, doc };
}
