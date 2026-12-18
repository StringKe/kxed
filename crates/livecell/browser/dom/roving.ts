// 一组元素里按方向键移动当前项的共享逻辑。各 bundle 引用时各自内联一份，因此保持无状态、无依赖。

// 下一项的下标：ArrowDown/ArrowUp 循环，Home/End 取两端，其他键保持原位；空列表返回 -1。
export function stepIndex(current: number, length: number, key: string): number {
  if (length === 0) return -1
  if (key === 'ArrowDown') return current < 0 ? 0 : (current + 1) % length
  if (key === 'ArrowUp') return current <= 0 ? length - 1 : current - 1
  if (key === 'Home') return 0
  if (key === 'End') return length - 1
  return current
}

// 一组格子只有一个 Tab 停靠点（当前项 tabindex=0，其余 -1），方向键移动焦点时停靠点跟着走。
export function roveFocus(cells: readonly HTMLElement[], target: HTMLElement) {
  for (const cell of cells) cell.tabIndex = cell === target ? 0 : -1
  target.focus({ preventScroll: true })
}
