<!-- A divider between two parts of the window: drag it, or focus it and use the arrows. It only reports; the
     owner decides what the new position is and when to save it (on release). -->
<script lang="ts">
  let {
    orientation,
    label,
    now,
    min,
    max,
    onMove,
    onKey,
    onRelease,
  }: {
    /** `vertical` stands between two panes side by side; `horizontal` between two stacked. */
    orientation: "vertical" | "horizontal";
    label: string;
    now: number;
    min: number;
    max: number;
    /** The pointer is at this place of the window while it is being dragged. */
    onMove: (x: number, y: number) => void;
    /** An arrow key was pressed; true when it moved the divider, and the key must not scroll anything else. */
    onKey: (key: string) => boolean;
    /** The drag or the key press is over: a good time to save. */
    onRelease: () => void;
  } = $props();

  let dragging = false;
  /** The arrow that moved it, until it is let go. */
  let held: string | null = null;

  function down(event: PointerEvent) {
    dragging = true;
    event.preventDefault();
    // Without the capture, a fast drag leaves the divider behind and the pointer over something else.
    (event.currentTarget as HTMLElement).setPointerCapture?.(event.pointerId);
  }
  function move(event: PointerEvent) {
    if (dragging) onMove(event.clientX, event.clientY);
  }
  function up() {
    if (!dragging) return;
    dragging = false;
    onRelease();
  }
  function keydown(event: KeyboardEvent) {
    if (!onKey(event.key)) return;
    event.preventDefault();
    held = event.key;
  }
  function keyup(event: KeyboardEvent) {
    if (held !== event.key) return;
    held = null;
    onRelease();
  }
</script>

<!-- A separator that can be focused is a widget (ARIA): the rules below only know the passive kind. -->
<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
<div
  class="divider {orientation}"
  role="separator"
  aria-orientation={orientation}
  aria-label={label}
  aria-valuenow={now}
  aria-valuemin={min}
  aria-valuemax={max}
  tabindex="0"
  onpointerdown={down}
  onpointermove={move}
  onpointerup={up}
  onpointercancel={up}
  onkeydown={keydown}
  onkeyup={keyup}
></div>

<style>
  .divider {
    position: relative;
    flex: none;
    background: var(--k-border);
    touch-action: none;
  }
  .vertical {
    width: 1px;
    cursor: col-resize;
  }
  .horizontal {
    height: 1px;
    cursor: row-resize;
  }
  /* A wider place to grab than the line itself. */
  .divider::before {
    content: "";
    position: absolute;
  }
  .vertical::before {
    inset: 0 -3px;
  }
  .horizontal::before {
    inset: -3px 0;
  }
  .divider:hover,
  .divider:focus-visible {
    background: var(--k-accent);
    outline: none;
  }
</style>
