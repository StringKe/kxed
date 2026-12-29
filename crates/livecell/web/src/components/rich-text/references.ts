export type ImageKind = 'local' | 'data' | 'external' | 'other'

export interface ImageRef {
  url: string
  line: number
  kind: ImageKind
  // 只有 img 引用的地址能写替代文字；背景图与封面是 null。
  alt: string | null
}

export const CSS_URL = /url\(\s*(?:"([^"]*)"|'([^']*)'|([^)'"\s]*))\s*\)/gi

export function srcsetUrls(srcset: string) {
  const urls: string[] = []
  // 地址里可以有逗号（data:），候选之间的逗号在描述符之后或紧贴地址末尾。
  const candidate = /[\s,]*(\S*[^\s,])(,+|\s+[^,]*,?|$)/g
  for (const match of srcset.matchAll(candidate)) urls.push(match[1])
  return urls
}

function elementUrls(element: Element) {
  const name = element.localName
  const attribute = (key: string) => element.getAttribute(key) ?? ''
  const urls: string[] = []
  if (name === 'img' || (name === 'source' && element.parentElement?.localName === 'picture')) urls.push(attribute('src'))
  if (name === 'img' || name === 'source') urls.push(...srcsetUrls(attribute('srcset')))
  if (name === 'video') urls.push(attribute('poster'))
  if (name === 'image' || name === 'feimage') urls.push(attribute('href') || attribute('xlink:href'))
  const css = name === 'style' ? (element.textContent ?? '') : attribute('style')
  for (const match of css.matchAll(CSS_URL)) urls.push(match[1] ?? match[2] ?? match[3] ?? '')
  return urls.filter(Boolean)
}

export function imageKind(url: string, local: (url: string) => boolean): ImageKind {
  if (local(url)) return 'local'
  if (/^data:image\//i.test(url)) return 'data'
  return /^\s*(?:https?:)?\/\//i.test(url) ? 'external' : 'other'
}

// template 的内容是惰性的，解析时不会加载图片。
export function fragment(html: string) {
  const template = document.createElement('template')
  template.innerHTML = html
  return template.content
}

export function lineAt(text: string, index: number) {
  let line = 1
  for (let at = text.indexOf('\n'); at >= 0 && at < index; at = text.indexOf('\n', at + 1)) line += 1
  return line
}

// 文档顺序，按地址去重；other（相对地址、片段引用）不算图片清单里的项。
export function imageRefs(html: string, local: (url: string) => boolean) {
  const found = new Map<string, ImageRef>()
  for (const element of fragment(html).querySelectorAll('*')) {
    const alt = element.localName === 'img' ? (element.getAttribute('alt') ?? '') : null
    for (const url of elementUrls(element)) {
      const kind = imageKind(url, local)
      const known = found.get(url)
      if (known) known.alt ??= alt
      if (known || kind === 'other') continue
      let index = html.indexOf(url)
      if (index < 0) index = html.indexOf(url.replaceAll('&', '&amp;'))
      found.set(url, { url, kind, alt, line: index < 0 ? 0 : lineAt(html, index) })
    }
  }
  return [...found.values()]
}
