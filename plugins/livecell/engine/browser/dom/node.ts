/** runtime 自建的浮层节点：属性、ARIA 与子节点一次写好。 */
export function node<K extends keyof HTMLElementTagNameMap>(tag: K, props: Partial<HTMLElementTagNameMap[K]>, attributes: Record<string, string> = {}, ...children: HTMLElement[]): HTMLElementTagNameMap[K] {
  const element = Object.assign(document.createElement(tag), props)
  for (const name in attributes) element.setAttribute(name, attributes[name]!)
  element.append(...children)
  return element
}
