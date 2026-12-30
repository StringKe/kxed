import { keepsClientValue } from './deferred-fields'
import { patchDomTree, type DomPatchOptions } from './dom-tree-patch'
import { isStreamPair, renderedStreamItems } from './stream'

function ignoreMode(from: Node, to: Node) {
  if (!from || !to || typeof (from as Element).hasAttribute !== 'function' || typeof (to as Element).hasAttribute !== 'function') return null
  const fromEl = from as Element
  const toEl = to as Element
  if (!fromEl.hasAttribute('data-livecell-ignore') || !toEl.hasAttribute('data-livecell-ignore')) return null
  return toEl.getAttribute('data-livecell-ignore') === 'children' ? 'children' : 'self'
}

// 把服务端渲染的 HTML 并进页面，保留浏览器自己的内容：`data-livecell-ignore` 里的图表与编辑器、流式列表已有的项、还没送达的隐藏字段值。
// 整块 morph、区域补丁与整页同步都走这里，不直接调 `patchDomTree`。
export function patchLiveTree(element: Element, html: string, options: Omit<DomPatchOptions, 'updating'> = {}): Element {
  const streams: Array<[Element, Element]> = []
  const patch = typeof window !== 'undefined' && window.Kxed?.patchDomTree ? window.Kxed.patchDomTree : patchDomTree
  const updated = patch(element, html, {
    ...options,
    updating: (from, to, skip, skipChildren) => {
      const ignored = ignoreMode(from, to)
      if (ignored === 'self') skip()
      else if (ignored === 'children') skipChildren()
      else if (isStreamPair(from, to)) {
        skipChildren()
        streams.push([from as Element, to as Element])
      } else if (keepsClientValue(from)) (to as Element).setAttribute('value', from.value)
    },
  })
  for (const [from, to] of streams) {
    for (const [rendered, existing] of renderedStreamItems(from, to)) {
      if (existing) patchLiveTree(existing, rendered.outerHTML)
      else from.append(rendered.cloneNode(true))
    }
  }
  return updated
}
