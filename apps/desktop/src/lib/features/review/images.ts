// The images a document refers to, loaded when they come near the screen: a big document must not read every picture
// it has, and what is not loaded weighs nothing. Their markup has no `src`, only `data-src`, so nothing is requested.

/** Calls back for each element watched when it comes within reach of the screen. */
export type Near = { watch(element: Element): void; stop(): void };

/** How far from the scrolling area an image is loaded. */
const REACH = "400px 0px";

/** Watches elements inside `scroller` with the browser's own observer. */
export function nearScreen(scroller: Element, onNear: (element: Element) => void): Near {
  const observer = new IntersectionObserver(
    (entries) => {
      for (const { isIntersecting, target } of entries) {
        if (!isIntersecting) continue;
        observer.unobserve(target);
        onNear(target);
      }
    },
    { root: scroller, rootMargin: REACH },
  );
  return { watch: (element) => observer.observe(element), stop: () => observer.disconnect() };
}

/** A block whose height changed: where its top is now, and its height before and after. From the first one down. */
export type Resized = { top: number; before: number; after: number };

/** How much what was wholly above `paneTop` grew: the text being read moved down by as much. */
export function shiftAbove(blocks: Resized[], paneTop: number): number {
  let moved = 0;
  let shift = 0;
  for (const { top, before, after } of blocks) {
    if (top - moved + before <= paneTop) shift += after - before;
    moved += after - before;
  }
  return shift;
}

/**
 * Loads the `img[data-src]` of `root` as they come near. `load` gives a data URL, or null when there is nothing to show:
 * then the image is its alt text. `scan` after the content changed.
 */
export function watchImages(
  root: Element,
  load: (href: string) => Promise<string | null>,
  watchNear: (onNear: (element: Element) => void) => Near,
) {
  let stopped = false;
  const seen = new WeakSet<Element>();

  function alt(element: Element) {
    const text = document.createElement("span");
    text.className = "alt";
    text.textContent = element.getAttribute("alt") ?? "";
    element.replaceWith(text);
  }

  async function show(element: Element) {
    const href = element.getAttribute("data-src");
    if (href === null) return;
    let url: string | null = null;
    try {
      url = await load(href);
    } catch (error) {
      console.error("review_image failed", error);
    }
    // The block it was in may have been drawn again, or the document closed.
    if (stopped || !root.contains(element)) return;
    if (url === null) return alt(element);
    element.removeAttribute("data-src");
    element.setAttribute("src", url);
  }

  const near = watchNear((element) => void show(element));

  return {
    scan() {
      for (const element of root.querySelectorAll("img[data-src]")) {
        if (seen.has(element)) continue;
        seen.add(element);
        near.watch(element);
      }
    },
    stop() {
      stopped = true;
      near.stop();
    },
  };
}
