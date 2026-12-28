import { cssMilliseconds } from '#runtime/dom/css-time'
import { markNavLoading } from './nav-feedback'
import { showRouteProgress } from '#runtime/ui/route-progress'
import { showRouteSkeleton } from '#runtime/ui/route-skeleton'

const ENTERING = 'kxedEntering'
const LEAVING = 'kxedLeaving'
const listeners = new WeakMap<HTMLElement, (event: AnimationEvent) => void>()
const leaving = new WeakMap<HTMLElement, number>()
const feedback = new WeakMap<HTMLElement, { timer: number; remove: Array<(immediate?: boolean) => void> }>()

// 取 CSS 时长 token 的毫秒数；取不到（没有样式引擎）返回 NaN，调用方据此不出骨架屏。
function tokenMs(root: HTMLElement, name: string) {
  const style = window.getComputedStyle?.(root)
  return style ? cssMilliseconds(style, name, NaN) : NaN
}

// 顶部进度条与链接加载态 0ms 立即呈现；骨架屏延迟 --kxed-delay-progress 后再出，避免快切页时主内容区闪白。
function startFeedback(root: HTMLElement, shape: string | undefined, source: Element | null | undefined, delay: number) {
  let entry = feedback.get(root)
  if (!entry) {
    entry = { timer: 0, remove: [showRouteProgress()] }
    if (delay >= 0) {
      entry.timer = window.setTimeout(() => {
        if (root.isConnected && leaving.has(root)) entry!.remove.push(showRouteSkeleton(root, shape))
      }, delay)
    }
    feedback.set(root, entry)
  }
  if (source) entry.remove.push(markNavLoading(source))
}

function clearFeedback(root: HTMLElement, immediate = false) {
  const entry = feedback.get(root)
  if (!entry) return
  if (entry.timer) window.clearTimeout(entry.timer)
  for (const remove of entry.remove) remove(immediate)
  feedback.delete(root)
}

/** 强制清理页面根上的导航离开态与进度/骨架反馈（用于 pageshow bfcache 返回或 runtime 销毁）。 */
export function clearLeaveFeedback(root: HTMLElement | null | undefined, immediate = true) {
  if (!root) return
  leaving.delete(root)
  delete root.dataset[LEAVING]
  clearFeedback(root, immediate)
}

// 跨页导航在途时立即写 data-kxed-leaving、顶部进度条与被点链接加载态，延迟后再按 data-kxed-skeleton 出占位；
// 几次导航重叠时按计数，最后一次结束才摘掉。
export function playLeave(root: HTMLElement, pending: Promise<unknown>, source?: Element | null) {
  const delay = feedback.has(root) ? NaN : tokenMs(root, '--kxed-delay-progress')
  leaving.set(root, (leaving.get(root) || 0) + 1)
  root.dataset[LEAVING] = ''
  startFeedback(root, source?.closest?.('[data-kxed-skeleton]')?.getAttribute('data-kxed-skeleton') ?? undefined, source, delay)
  const done = () => {
    const left = (leaving.get(root) || 1) - 1
    if (left > 0) return void leaving.set(root, left)
    leaving.delete(root)
    delete root.dataset[LEAVING]
    clearFeedback(root, false)
  }
  pending.then(done, done)
}

// 仅当连续导航时上一次淡入属性尚未摘除，才先删再强制回流以重播淡入；正常切页直接写入，避免 morph 后整树同步重排。
// 只认 main 或页面根直接子元素的淡入结束，内容里通知等元素冒泡上来的 animationend 不算。
export function playEntrance(root: HTMLElement) {
  const previous = listeners.get(root)
  if (previous) root.removeEventListener('animationend', previous)
  if (Object.hasOwn(root.dataset, ENTERING)) {
    delete root.dataset[ENTERING]
    void root.offsetWidth
  }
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
