// "Update" from end to end: what the steps with the agents say goes to the install, and the install closes them.

import { createInstalling, type InstallingDeps } from "./installing";
import { createPreparing, type Preparation, type PreparingDeps } from "./preparing";
import type { Progress } from "./progress";

export type UpdateFlowDeps = Omit<PreparingDeps, "show"> &
  Pick<InstallingDeps, "download" | "install" | "toast" | "dismiss"> & {
    showPreparation: (preparation: Preparation | null) => void;
    showProgress: (progress: Progress | null) => void;
  };

export function createUpdateFlow(deps: UpdateFlowDeps) {
  const preparing = createPreparing({
    ...deps,
    show: (next) => {
      deps.showPreparation(next);
      // `installing` is declared below: `show` is only called from a look or a press, never while `preparing` is made.
      installing.prepared(next);
    },
  });
  const installing = createInstalling({
    ...deps,
    preparing: { start: () => preparing.start(), close: () => preparing.close() },
    show: deps.showProgress,
  });
  return { preparing, installing };
}
