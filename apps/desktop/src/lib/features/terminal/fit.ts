/** Whether a terminal of this size can be fitted. A hidden one has none, and its program would redraw for 0 columns. */
export const fitWhenVisible = (size: { width: number; height: number }): boolean => size.width > 0 && size.height > 0;
