import { CSS_URL, srcsetUrls } from './references'
import { editSource, readSource } from './source'
import type { Surface } from './surface'

const attributeText = (text: string) => text.replaceAll('&', '&amp;').replaceAll('"', '&quot;')

export interface Anchor {
  range?: Range
  ace?: any
  offset?: number
}

export function anchorAt(surface: Surface, range?: Range): Anchor {
  if (surface.mode === 'html') {
    const view = surface.source()
    if (view?.ace) {
      const { row, column } = view.ace.getCursorPosition()
      return { ace: view.ace.session.doc.createAnchor(row, column) }
    }
    return { offset: view?.area?.selectionStart ?? 0 }
  }
  const { jodit } = surface
  const current: Range | null = range ?? jodit.s.range
  if (current && jodit.editor.contains(current.startContainer)) return { range: current.cloneRange() }
  const end: Range = jodit.editor.ownerDocument.createRange()
  end.selectNodeContents(jodit.editor)
  end.collapse(false)
  return { range: end }
}

export function insertImage(surface: Surface, url: string, anchor: Anchor) {
  const snippet = `<img src="${attributeText(url)}" alt="">`
  if (surface.mode === 'html') {
    const view = surface.source()
    if (!view) return
    if (view.ace && anchor.ace) {
      view.ace.session.insert(anchor.ace.getPosition(), snippet)
      anchor.ace.detach()
    } else if (view.ace) view.ace.insert(snippet)
    else {
      const at = Math.min(anchor.offset ?? view.area!.value.length, view.area!.value.length)
      editSource(view, [{ from: at, to: at, text: snippet }])
    }
    return surface.sourceChanged()
  }
  const { jodit } = surface
  const image: HTMLImageElement = jodit.createInside.element('img')
  image.setAttribute('src', url)
  image.setAttribute('alt', '')
  const range = anchor.range && jodit.editor.contains(anchor.range.startContainer) ? anchor.range : anchorAt(surface).range!
  const selection = jodit.editor.ownerDocument.defaultView!.getSelection()!
  const atCaret = selection.rangeCount > 0 && selection.isCollapsed && selection.anchorNode === range.startContainer && selection.anchorOffset === range.startOffset
  range.collapse(true)
  range.insertNode(image)
  const holder = image.parentElement!
  // 空段落里占位的换行随图片到位去掉。
  if (holder !== jodit.editor && holder.childNodes.length <= 3 && !holder.textContent) holder.querySelector(':scope > br')?.remove()
  // 同一处接着插下一张时排在这张后面。
  range.setStartAfter(image)
  range.collapse(true)
  if (atCaret) {
    selection.removeAllRanges()
    selection.addRange(range.cloneRange())
  }
  jodit.synchronizeValues()
}

// 只认整个地址，不认别的地址里的同名片段。
function occurrences(text: string, url: string, replacement: string) {
  const edits: { from: number; to: number; text: string }[] = []
  for (const form of new Set([url, url.replaceAll('&', '&amp;')])) {
    for (let from = text.indexOf(form); from >= 0; from = text.indexOf(form, from + form.length)) {
      if (!/[\w./%-]/.test(text[from - 1] ?? '') && !/[\w./%?=-]/.test(text[from + form.length] ?? '')) edits.push({ from, to: from + form.length, text: replacement })
    }
  }
  return edits.sort((a, b) => a.from - b.from)
}

function swapCss(css: string, from: string, to: string) {
  return css.replace(CSS_URL, (match, double, single, bare) => ((double ?? single ?? bare) === from ? `url("${to}")` : match))
}

export function replaceUrl(surface: Surface, from: string, to: string) {
  if (surface.mode === 'html') {
    const view = surface.source()
    if (!view) return
    editSource(view, occurrences(readSource(view), from, to))
    return surface.sourceChanged()
  }
  const { jodit } = surface
  for (const element of Array.from(jodit.editor.querySelectorAll('*')) as Element[]) {
    for (const name of ['src', 'poster', 'href', 'xlink:href']) {
      if (element.getAttribute(name) === from && !(name === 'href' && element.localName === 'a')) element.setAttribute(name, to)
    }
    const srcset = element.getAttribute('srcset')
    if (srcset && srcsetUrls(srcset).includes(from)) element.setAttribute('srcset', srcset.replaceAll(from, to))
    const style = element.getAttribute('style')
    if (style?.includes('url(')) element.setAttribute('style', swapCss(style, from, to))
    if (element.localName === 'style') element.textContent = swapCss(element.textContent ?? '', from, to)
  }
  jodit.synchronizeValues()
}

// 删掉引用这个地址的图片；背景图只去掉 url()，元素与文字保留。
export function removeUrl(surface: Surface, url: string) {
  if (surface.mode === 'html') {
    const view = surface.source()
    if (!view) return
    const carriers = /<(?:img|source|image)\b(?:"[^"]*"|'[^']*'|[^'">])*>|\sposter\s*=\s*(?:"[^"]*"|'[^']*')|url\(\s*(?:&quot;|["'])?[^)]*?(?:&quot;|["'])?\s*\)/gi
    const edits = [...readSource(view).matchAll(carriers)].filter((match) => occurrences(match[0], url, '').length > 0).map((match) => ({ from: match.index, to: match.index + match[0].length, text: match[0].startsWith('url') ? 'none' : '' }))
    editSource(view, edits)
    return surface.sourceChanged()
  }
  const { jodit } = surface
  for (const element of Array.from(jodit.editor.querySelectorAll('*')) as HTMLElement[]) {
    const name = element.localName
    const srcset = element.getAttribute('srcset') ?? ''
    if ((name === 'img' || name === 'source' || name === 'image') && (element.getAttribute('src') === url || element.getAttribute('href') === url || srcsetUrls(srcset).includes(url))) {
      element.remove()
      continue
    }
    if (element.getAttribute('poster') === url) element.removeAttribute('poster')
    const style = element.getAttribute('style')
    if (style?.includes('url('))
      element.setAttribute(
        'style',
        style.replace(CSS_URL, (match, double, single, bare) => ((double ?? single ?? bare) === url ? 'none' : match)),
      )
    if (name === 'style') element.textContent = (element.textContent ?? '').replace(CSS_URL, (match, double, single, bare) => ((double ?? single ?? bare) === url ? 'none' : match))
  }
  jodit.synchronizeValues()
}
