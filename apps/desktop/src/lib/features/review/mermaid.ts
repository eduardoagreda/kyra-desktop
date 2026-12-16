// Mermaid diagrams. The library is big, so it is loaded the first time a document has a diagram and never before; a
// document is untrusted, so it runs in strict mode (no click handlers, no HTML in labels).

type Mermaid = typeof import("mermaid").default;

let loading: Promise<Mermaid> | null = null;

function load(): Promise<Mermaid> {
  loading ??= import("mermaid")
    .then(({ default: mermaid }) => {
      mermaid.initialize({ startOnLoad: false, securityLevel: "strict", theme: "dark" });
      return mermaid;
    })
    .catch((error) => {
      // The next diagram tries again.
      loading = null;
      throw error;
    });
  return loading;
}

/**
 * `svg` with links that lead nowhere. A click is ours to stop, but the webview's own menu can open a link, and that
 * would take the app's window to the address.
 */
function withoutLinks(svg: string): string {
  const holder = document.createElement("template");
  holder.innerHTML = svg;
  for (const link of holder.content.querySelectorAll("a")) {
    link.removeAttribute("href");
    link.removeAttribute("xlink:href");
  }
  return holder.innerHTML;
}

/** Mermaid draws into the page, so two diagrams at once would share its scratch elements. */
let queue: Promise<unknown> = Promise.resolve();

/** The diagram `source` as an SVG, or why it could not be drawn. `id` is unique on the page while it is drawn. */
export function renderMermaid(id: string, source: string): Promise<{ svg: string } | { error: string }> {
  const drawn = queue.then(async () => {
    try {
      const { svg } = await (await load()).render(id, source);
      return { svg: withoutLinks(svg) };
    } catch (error) {
      // A diagram that fails leaves its scratch elements, and an error drawing, in the page.
      document.getElementById(`d${id}`)?.remove();
      document.getElementById(id)?.remove();
      return { error: error instanceof Error ? error.message : String(error) };
    }
  });
  queue = drawn;
  return drawn;
}
