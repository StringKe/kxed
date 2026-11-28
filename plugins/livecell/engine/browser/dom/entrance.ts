import { showRouteProgress } from './route-progress'
import { showRouteSkeleton } from './route-skeleton'

const ENTERING = 'kxedEntering'
const LEAVING = 'kxedLeaving'
const listeners = new WeakMap<HTMLElement, (event: AnimationEvent) => void>()
const leaving = new WeakMap<HTMLElement, number>()
const feedback = new WeakMap<HTMLElement, { timer: number; remove: (() => void)[] }>()

// 取 CSS 时长 token 的毫秒数；取不到（没有样式引擎）返回 NaN，调用方据此不出反馈。
function tokenMs(root: HTMLElement, name: string) {
  const value = window.getComputedStyle?.(root).getPropertyValue(name).trim() ?? ''
  return parseFloat(value) * (value.endsWith('ms') ? 1 : 1000)
}

// 在途超过 --kxed-delay-progress 才出进度条与占位：短往返不闪；响应到达或失败时一并撤掉。
function scheduleFeedback(root: HTMLElement, shape: string | undefined) {
  if (feedback.has(root)) return
  const delay = tokenMs(root, '--kxed-delay-progress')
  if (!(delay >= 0)) return
  const entry: { timer: number; remove: (() => void)[] } = {
    timer: window.setTimeout(() => {
      if (root.isConnected && leaving.has(root)) entry.remove.push(showRouteProgress(), showRouteSkeleton(root, shape))
    }, delay),
    remove: [],
  }
  feedback.set(root, entry)
}

function clearFeedback(root: HTMLElement) {
  const entry = feedback.get(root)
  if (!entry) return
  window.clearTimeout(entry.timer)
  for (const remove of entry.remove) remove()
  feedback.delete(root)
}

// 跨页导航在途时写 data-kxed-leaving，并按 data-kxed-skeleton 声明的形状（list、list-select、list-media、list-media-select、list-search、form、form-tabs、detail、dashboard，缺省通用页）出占位与顶部进度条；
// 几次导航重叠时按计数，最后一次结束才摘掉。
export function playLeave(root: HTMLElement, pending: Promise<unknown>, source?: Element | null) {
  leaving.set(root, (leaving.get(root) || 0) + 1)
  root.dataset[LEAVING] = ''
  scheduleFeedback(root, source?.closest('[data-kxed-skeleton]')?.getAttribute('data-kxed-skeleton') ?? undefined)
  const done = () => {
    const left = (leaving.get(root) || 1) - 1
    if (left > 0) return void leaving.set(root, left)
    leaving.delete(root)
    delete root.dataset[LEAVING]
    clearFeedback(root)
  }
  pending.then(done, done)
}

// 先摘掉再在下一次样式计算后写回：连续两次导航时属性一直在，不重新触发就不会再播一次淡入。
// 只认 main 或页面根直接子元素的淡入结束，内容里通知等元素冒泡上来的 animationend 不算。
export function playEntrance(root: HTMLElement) {
  const previous = listeners.get(root)
  if (previous) root.removeEventListener('animationend', previous)
  delete root.dataset[ENTERING]
  void root.offsetWidth
  root.dataset[ENTERING] = ''
  const finish = (event: AnimationEvent) => {
    const target = event.target as HTMLElement | null
    if (event.animationName !== 'kxed-fade' || !target || (target.tagName !== 'MAIN' && target.parentElement !== root)) return
    root.removeEventListener('animationend', finish)
    listeners.delete(root)
    delete root.dataset[ENTERING]
  }
  listeners.set(root, finish)
  root.addEventListener('animationend', finish)
}
