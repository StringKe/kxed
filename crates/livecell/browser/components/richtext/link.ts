import { Mark } from '@tiptap/core'

const MAX_HREF_BYTES = 2048

// 与服务端的 href 规则逐条相同：不接受空格与控制字符、相对地址和白名单外的协议。不合法时返回 null。
export function safeHref(raw: string | null | undefined, protocols: readonly string[]): string | null {
  const href = raw?.trim() ?? ''
  if (/[ \p{Cc}]/u.test(href) || new TextEncoder().encode(href).length > MAX_HREF_BYTES) return null
  const protocol = /^([a-z][a-z0-9+.-]*):/i.exec(href)?.[1].toLowerCase()
  if (!protocol || !protocols.includes(protocol)) return null
  return /^https?$/.test(protocol) && !/^https?:\/\/./i.test(href) ? null : href
}

// 链接要么带 href，要么带站内目标 target；target 只是应用里的标识，不能渲染成 <a target>。
// offers 判断本字段此刻有没有这个目标：从别的字段粘贴来的目标会让服务端拒绝整份文档，只留文字。
export function linkMark(protocols: readonly string[], offers: (target: string) => boolean) {
  return Mark.create({
    name: 'link',
    // 与 to_html 一样排在最外层，链接里的文字才能换颜色。
    priority: 1000,
    inclusive: false,
    addAttributes() {
      return {
        href: {
          default: null,
          validate: 'string|null',
          parseHTML: (element: HTMLElement) => (element.dataset.kxedTarget ? null : safeHref(element.getAttribute('href'), protocols)),
        },
        target: {
          default: null,
          validate: 'string|null',
          parseHTML: (element: HTMLElement) => element.dataset.kxedTarget || null,
        },
      }
    },
    parseHTML() {
      return [
        { tag: 'a[data-kxed-target]:not([data-kxed-target=""])', getAttrs: (element: HTMLElement) => (offers(element.dataset.kxedTarget!) ? null : false) },
        { tag: 'a[href]', getAttrs: (element: HTMLElement) => (!element.dataset.kxedTarget && safeHref(element.getAttribute('href'), protocols) ? null : false) },
      ]
    },
    renderHTML({ mark }) {
      const target: string | null = mark.attrs.target
      const href = safeHref(mark.attrs.href, protocols)
      const place = target ? { 'data-kxed-target': target } : href ? { href } : {}
      return ['a', { ...place, rel: 'noopener noreferrer nofollow' }, 0]
    },
  })
}
