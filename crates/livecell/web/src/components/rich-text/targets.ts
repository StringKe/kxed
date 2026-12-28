import type { LinkTargets, Text } from './config'
import type { Jodit, JoditStatic } from './loader'

const REMOVE = 'kxed:remove'

function linkAround(editor: Jodit): HTMLAnchorElement | null {
  let node: Node | null = editor.s.current()
  if (!node) {
    const range: Range | undefined = editor.s.range
    node = range?.startContainer.nodeType === 1 ? (range.startContainer.childNodes[range.startOffset] ?? range.startContainer) : null
  }
  for (; node && node !== editor.editor; node = node.parentNode) if ((node as Element).localName === 'a') return node as HTMLAnchorElement
  return null
}

// 站点链接写成 <a data-site-id="...">，不带 href：点击去向由显示端按这个属性决定。
export function applyTarget(editor: Jodit, targets: LinkTargets, value: string | null, image: Element | null) {
  const existing = image?.closest('a') ?? linkAround(editor)
  if (existing && editor.editor.contains(existing)) {
    if (value === null) existing.replaceWith(...existing.childNodes)
    else {
      existing.setAttribute(targets.attribute, value)
      existing.removeAttribute('href')
    }
  } else if (value !== null) {
    const link: HTMLAnchorElement = editor.createInside.element('a')
    link.setAttribute(targets.attribute, value)
    const range: Range = editor.s.range
    if (image) {
      image.before(link)
      link.append(image)
    } else if (!range.collapsed) {
      link.append(range.extractContents())
      range.insertNode(link)
    } else {
      const label = targets.options.find(([option]) => option === value)?.[1] ?? value
      link.textContent = label
      range.insertNode(link)
    }
    editor.s.setCursorAfter(link)
  }
  editor.setEditorValue()
}

const escapeHtml = (text: string) => text.replace(/[&<>"]/g, (char) => `&#${char.charCodeAt(0)};`)

export function targetControl(targets: LinkTargets, text: Text, ctor: JoditStatic, selectedImage: () => Element | null) {
  // 下拉项的键或文字与 Jodit 某个控件同名时，它会把那个控件塞进下拉：键带前缀，文字经模板给。
  const labels = new Map([...targets.options.map(([value, label]) => ['kxed:=' + value, label] as const), [REMOVE, text.removeLink] as const])
  return {
    name: 'kxedTarget',
    text: targets.label,
    tooltip: targets.label,
    list: ctor.atom([...labels.keys()]),
    childTemplate: (_editor: Jodit, key: string) => `<span>${escapeHtml(labels.get(key) ?? key)}</span>`,
    exec(editor: Jodit, _current: unknown, { control }: { control: { args?: unknown[] } }) {
      const [first] = control.args ?? []
      const key = typeof first === 'string' ? first : ''
      // 返回 false 时 Jodit 才展开下拉：点的是按钮本身。
      if (!key) return false
      applyTarget(editor, targets, key === REMOVE ? null : key.slice('kxed:='.length), selectedImage())
      return undefined
    },
  }
}
