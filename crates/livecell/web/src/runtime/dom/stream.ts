// 列表差量：data-kxed-stream 容器的直接子元素按 data-kxed-stream-key 识别。
// 服务端不保留已插入的项，整页 morph 只把渲染里带 key 的项按 key 并入，不删浏览器里已有的项。
const STREAM_ATTRIBUTE = 'data-kxed-stream'
const STREAM_KEY_ATTRIBUTE = 'data-kxed-stream-key'

interface StreamInsert {
  name: string
  key: string
  html: string
  at: 'start' | 'end'
  limit?: number
}

export function streamInsert(effect: StreamInsert) {
  const container = streamContainer(effect.name)
  if (!container) return
  const template = document.createElement('template')
  template.innerHTML = effect.html
  const item = template.content.firstElementChild
  if (!item) throw new Error('Stream item ' + effect.key + ' has no element')
  item.setAttribute(STREAM_KEY_ATTRIBUTE, effect.key)
  const existing = streamItem(container, effect.key)
  if (existing) existing.replaceWith(item)
  else if (effect.at === 'start') container.prepend(item)
  else container.append(item)
  if (effect.limit === undefined) return
  const items = streamItems(container)
  const excess = items.length - effect.limit
  if (excess <= 0) return
  const removed = effect.at === 'start' ? items.slice(items.length - excess) : items.slice(0, excess)
  for (const stale of removed) stale.remove()
}

export function streamDelete(name: string, key: string) {
  const container = streamContainer(name)
  if (container) streamItem(container, key)?.remove()
}

// 渲染出的带 key 项与浏览器里已有的同 key 项配对；morph 跳过容器的子节点后按它原位更新或接到末尾，其余已有项保持不动。
export function renderedStreamItems(from: Element, to: Element) {
  return Array.from(to.children).flatMap((rendered): [Element, Element | undefined][] => {
    const key = rendered.getAttribute(STREAM_KEY_ATTRIBUTE)
    return key ? [[rendered, streamItem(from, key)]] : []
  })
}

export function isStreamPair(from: Node, to: Node) {
  if (!(from instanceof Element) || !(to instanceof Element)) return false
  const name = from.getAttribute(STREAM_ATTRIBUTE)
  return name !== null && name === to.getAttribute(STREAM_ATTRIBUTE)
}

function streamContainer(name: string) {
  for (const candidate of Array.from(document.querySelectorAll('[' + STREAM_ATTRIBUTE + ']'))) {
    if (candidate.getAttribute(STREAM_ATTRIBUTE) === name) return candidate
  }
  return null
}

function streamItem(container: Element, key: string) {
  return streamItems(container).find((item) => item.getAttribute(STREAM_KEY_ATTRIBUTE) === key)
}

function streamItems(container: Element) {
  return Array.from(container.children).filter((item) => item.hasAttribute(STREAM_KEY_ATTRIBUTE))
}
