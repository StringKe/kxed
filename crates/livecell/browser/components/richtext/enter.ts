const BLOCKS = new Set(['div', 'p', 'section', 'article', 'aside', 'header', 'footer', 'nav', 'main', 'ul', 'ol', 'li', 'table', 'blockquote', 'pre', 'figure', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'dl', 'dt', 'dd', 'details', 'summary', 'figcaption'])
const FLOWS = /(?:^|\s|-)(?:flex|grid)$/

// 光标直接写在 flex 或 grid 的格子里时返回那个格子；格子里另有段落时按段落正常分段。
export function flowCell(range: Range, root: HTMLElement): Element | null {
  const view = root.ownerDocument.defaultView!
  let node: Node | null = range.startContainer
  let nearest: Element | null = null
  for (; node && node !== root; node = node.parentNode) {
    if (node.nodeType !== 1) continue
    const element = node as Element
    if (!nearest && BLOCKS.has(element.localName)) nearest = element
    const parent = element.parentElement
    if (!parent || !FLOWS.test(view.getComputedStyle(parent).display)) continue
    const holdsBlock = Array.from(element.children).some((child) => BLOCKS.has(child.localName))
    return (nearest ?? element) === element && !holdsBlock ? element : null
  }
  return null
}

// 空编辑区里直接打字会得到裸文字，先放一个空段落接住光标。
export function startParagraph(root: HTMLElement, tag: string) {
  if (root.firstChild) return
  const doc = root.ownerDocument
  const block = doc.createElement(tag)
  block.append(doc.createElement('br'))
  root.append(block)
  if (doc.activeElement === root) doc.defaultView!.getSelection()!.collapse(block, 0)
}

export function breakInCell(range: Range, cell: Element) {
  const doc = cell.ownerDocument
  range.deleteContents()
  const br = doc.createElement('br')
  range.insertNode(br)
  // 格子末尾的单个换行不占一行，补一个光标才落到下一行。
  const rest = doc.createRange()
  rest.setStartAfter(br)
  rest.setEnd(cell, cell.childNodes.length)
  const tail = rest.cloneContents()
  if (!tail.textContent && !tail.querySelector('br,img')) br.after(doc.createElement('br'))
  const selection = doc.defaultView!.getSelection()!
  const caret = doc.createRange()
  caret.setStartAfter(br)
  caret.collapse(true)
  selection.removeAllRanges()
  selection.addRange(caret)
}
