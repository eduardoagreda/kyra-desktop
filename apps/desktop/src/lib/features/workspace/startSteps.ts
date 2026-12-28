// What Kyra does when it starts, where the order matters and no step may stop the ones after it.

/** Runs the steps in order, each after the one before ends. One that fails is logged and the next still runs. */
export async function inOrder(steps: (() => unknown)[]): Promise<void> {
  for (const step of steps) {
    try {
      await step();
    } catch (cause) {
      console.error("a start step failed", cause);
    }
  }
}
