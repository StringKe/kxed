import { node } from '#runtime/dom/node'

export interface AnnounceOptions {
  /** 打断正在念的内容，只用于必须马上知道的错误。 */
  assertive?: boolean
}

// 读屏念完就用不着了；留着会让方向键浏览时碰到旧消息。
const STAY_MS = 7000
const queued = new Set<string>()

// 服务端外壳在页面根之外渲染好两个播报区；没有这层外壳的页面第一次播报时补一个。
function region(level: 'polite' | 'assertive') {
  const id = 'kxed-announce-' + level
  const existing = document.getElementById(id)
  if (existing) return existing
  const created = node('div', { id, className: 'kxed-sr-only' }, { role: 'log', 'aria-live': level, 'aria-relevant': 'additions' })
  document.body.append(created)
  return created
}

// 让读屏念一句话，界面上不显示：`announce('已移除')`，错误用 `announce('上传失败', { assertive: true })`。
// 文案由调用方按页面语言取好。同一段脚本里重复的只念一次，之后再调用时相同文本照样再念。
// shortcut: 原生模态 dialog（离开确认框）打开期间浏览器停用它外面的内容，念不出来；要在那里播报时把播报区移进 dialog。
export function announce(message: string, { assertive = false }: AnnounceOptions = {}) {
  const level = assertive ? 'assertive' : 'polite'
  const text = message.trim()
  const key = level + ':' + text
  if (!text || queued.has(key)) return
  queued.add(key)
  queueMicrotask(() => {
    queued.delete(key)
    const line = node('div', { textContent: text })
    region(level).append(line)
    setTimeout(() => line.remove(), STAY_MS)
  })
}
