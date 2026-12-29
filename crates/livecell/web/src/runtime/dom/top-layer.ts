// 锚点浮层与通知栈显示期间用 popover="manual" 放进浏览器顶层：不被祖先裁切，也不受祖先层叠上下文限制，彼此按打开先后叠放。开合、动画与点外部关闭仍归各组件。
// 浮层脚本被打进多个脚本包，这里不留模块级状态，一律看元素自己。
/** 已在顶层的先退出再进入，重新排到最上面：收起途中重开的浮层、又来新通知的栈都算最后打开。两步之间没有绘制，动画与焦点不受影响。 */
export function enterTopLayer(element: HTMLElement) {
  if (typeof element.showPopover !== 'function' || !element.isConnected) return
  leaveTopLayer(element)
  element.setAttribute('popover', 'manual')
  element.showPopover()
}

/** 移除属性时浏览器随即把元素撤出顶层。属性不能留着：没打开的 popover 按浏览器默认样式是 display: none。 */
export function leaveTopLayer(element: HTMLElement) {
  element.removeAttribute('popover')
}

/** 节点被移出再插回文档时浏览器会关掉它和里面的 popover。按文档顺序补开，父菜单先于子菜单，子菜单仍在上面；通知栈随后重新排到最上，不被补开的浮层盖住。 */
export function restoreTopLayer() {
  if (typeof document === 'undefined') return
  const closed = document.querySelectorAll?.<HTMLElement>('[data-kxed-floating][popover]:not(:popover-open)') ?? []
  if (closed.length === 0) return
  for (const panel of closed) {
    // showPopover 会聚焦面板里带 autofocus 的字段，抢走用户正在输入的那一格；停用期间没有可聚焦的字段。
    const { inert } = panel
    panel.inert = true
    panel.showPopover()
    panel.inert = inert
  }
  for (const stack of document.querySelectorAll<HTMLElement>('.kxed-notifications:popover-open')) enterTopLayer(stack)
}
