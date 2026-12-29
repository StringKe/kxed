const TICK_MS = 250
/** runtime 自建的会自动收起的提示停留这么久。 */
export const NOTICE_MS = 5000

// 通知到点收起：指针停在通知栈上时全部停表，焦点只停自己那一条，离开后按完整时长重新计。通知要先挂进栈里再调用。
// 焦点不停全栈：带焦点的通知被关掉、从 DOM 移除时不派发 focusout，其余通知会一直停着。
export function countdown(root: HTMLElement, ms: number, expire: () => void, clock = { left: ms }) {
  const stack = root.closest<HTMLElement>('.kxed-notifications') ?? root
  const lifetime = new AbortController()
  const { signal } = lifetime
  let timer: ReturnType<typeof setInterval> | undefined
  let last = 0
  const stop = () => clearInterval(timer)
  // 经别的途径移出页面的通知不再通知这里，下一次计时或指针事件发现后撤掉栈上的监听。
  const dispose = () => {
    lifetime.abort()
    stop()
  }
  const tick = () => {
    if (!root.isConnected) return dispose()
    // 后台标签页的定时器会被降频，按真实流逝时间扣减才不会拉长停留。
    const now = Date.now()
    clock.left -= now - last
    last = now
    if (clock.left > 0) return
    stop()
    expire()
  }
  const start = () => {
    stop()
    last = Date.now()
    if (clock.left > 0) timer = setInterval(tick, TICK_MS)
  }
  const resume = (event: Event) => {
    if (!root.isConnected) return dispose()
    const focused = event.type === 'focusout' ? ((event as FocusEvent).relatedTarget as Node | null) : document.activeElement
    if (root.contains(focused) || (event.type === 'focusout' && stack.matches(':hover'))) return
    clock.left = ms
    start()
  }
  stack.addEventListener('mouseenter', stop, { signal })
  stack.addEventListener('mouseleave', resume, { signal })
  root.addEventListener('focusin', stop, { signal })
  root.addEventListener('focusout', resume, { signal })
  if (!stack.matches(':hover')) start()
  return dispose
}
