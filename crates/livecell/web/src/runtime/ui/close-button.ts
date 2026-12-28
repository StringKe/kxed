import { node } from '#runtime/dom/node'

// runtime 自建的关闭、移除键与服务端 sdui::close_button 同一结构，样式全在 buttons.css；叉号与 sdui::icons::x() 的输出逐字相同。
const ICON = '<svg viewBox="0 0 24 24" width="1em" height="1em" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M18 6 6 18"/><path d="m6 6 12 12"/></svg>'

export interface CloseButtonOptions {
  label?: string
  labelledby?: string
  size?: 'xs' | 'sm' | 'md' | 'lg' | 'xl'
  transparent?: boolean
  className?: string
}

export function closeButton(options: CloseButtonOptions): HTMLButtonElement {
  const className = options.className ? `kxed-close-button ${options.className}` : 'kxed-close-button'
  const attributes: Record<string, string> = { 'data-kxed-size': options.size ?? 'md' }
  if (options.transparent) attributes['data-variant'] = 'transparent'
  if (options.label) attributes['aria-label'] = options.label
  if (options.labelledby) attributes['aria-labelledby'] = options.labelledby
  return node('button', { type: 'button', className }, attributes, node('span', { className: 'kxed-close-icon', innerHTML: ICON }, { 'aria-hidden': 'true' }))
}
