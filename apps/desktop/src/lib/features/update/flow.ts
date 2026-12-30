// "Update" from end to end: what the steps with the agents say goes to the install, and the install closes them.

import { createInstalling, type InstallingDeps } from "./installing";
import { createPreparing, type Preparation, type PreparingDeps } from "./preparing";
import { createPaced } from "./paced";
import { createPause, type Pause, type PauseDeps } from "./pause";
import type { Progress } from "./progress";

export type UpdateFlowDeps = Omit<PreparingDeps, "show"> &
  Pick<InstallingDeps, "download" | "prepare" | "install" | "ready" | "underWay" | "toast" | "dismiss"> &
  Pick<PauseDeps, "visible"> & {
    showPause: (pause: Pause | null) => void;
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
  const paced = createPaced(deps.showProgress, deps.timers);
  const pause = createPause({
    ...deps,
    show: deps.showPause,
    saved: () => preparing.saved(),
    restart: () => void installing.restart(),
    again: () => void installing.saveAgain(),
  });
  const installing = createInstalling({
    ...deps,
    pause,
    seen: paced.seen,
    preparing: { start: () => preparing.start(), close: () => preparing.close() },
    show: paced.show,
  });
  return { preparing, installing, pause };
}
