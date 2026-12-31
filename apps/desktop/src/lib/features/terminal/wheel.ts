// A trackpad or a wheel moved sideways. xterm reports only up and down, so a program with a wide block of its own to
// move, as Claude Code's, never knew.

import type { Terminal } from "@xterm/xterm";

/** The parts of xterm that report the mouse; private to xterm, so any of it may be missing. */
interface MouseCore {
  coreMouseService?: {
    areMouseEventsActive: boolean;
    triggerMouseEvent: (event: Place & { button: number; action: number; ctrl: boolean; alt: boolean; shift: boolean }) => boolean;
  };
  _mouseService?: { getMouseReportCoords: (event: MouseEvent, element: HTMLElement) => Place | undefined };
  _renderService?: { dimensions?: { css?: { cell?: { width: number } } } };
  screenElement?: HTMLElement;
}
type Place = { col: number; row: number; x: number; y: number };

/** xterm's numbers for the wheel and for where it goes: with it, these two are its buttons 66 and 67. */
const WHEEL = 4;
const LEFT = 2;
const RIGHT = 3;

/** How far the wheel went sideways, or 0 when it went mostly up or down. Shift turns a wheel that has no sideways. */
function across({ deltaX, deltaY, shiftKey }: WheelEvent): number {
  if (shiftKey && deltaX === 0) return deltaY;
  return Math.abs(deltaX) > Math.abs(deltaY) ? deltaX : 0;
}

/** Reports it to a program that follows the mouse, once for each column. Without one, it moves nothing, as before. */
export function wheelSideways(terminal: Terminal) {
  let rest = 0;
  terminal.attachCustomWheelEventHandler((event) => {
    const core: MouseCore | undefined = (terminal as any)._core;
    const reports = core?.coreMouseService;
    const width = core?._renderService?.dimensions?.css?.cell?.width;
    const moved = across(event);
    if (!reports?.areMouseEventsActive || !width || !moved || !core?.screenElement) return true;
    const place = core._mouseService?.getMouseReportCoords(event, core.screenElement);
    if (!place) return true;
    if (Math.sign(moved) !== Math.sign(rest)) rest = 0;
    rest += event.deltaMode === WheelEvent.DOM_DELTA_PIXEL ? moved / width : moved;
    const columns = Math.trunc(rest);
    rest -= columns;
    const action = columns < 0 ? LEFT : RIGHT;
    for (let i = 0; i < Math.abs(columns); i++) {
      reports.triggerMouseEvent({ ...place, button: WHEEL, action, ctrl: false, alt: false, shift: false });
    }
    return false;
  });
}
