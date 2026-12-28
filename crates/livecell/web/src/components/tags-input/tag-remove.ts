import type { KxedPlugin } from '#runtime/behavior/contract'

// Cascader 与 TreeSelect 多选的已选项排在触发器外，触发器不是文字输入：聚焦触发器按 Backspace 点掉最后一个已选项的移除键，与 TagsInput 在输入框里退格删掉末项同一手感。移除照旧走移除键自己的 data-livecell-click，新值由服务端算好。
const REMOVE = '.kxed-tag-close'

export function lastRemovable(tags: ParentNode | null): HTMLElement | null {
  const keys = tags ? Array.from(tags.querySelectorAll<HTMLElement>(REMOVE)) : []
  for (let index = keys.length - 1; index >= 0; index -= 1) if (!keys[index].hasAttribute('disabled')) return keys[index]
  return null
}

// 移除键随它的已选项一起被 morph 删掉，焦点会落回 body；改交给同一字段的触发器或输入框，键盘用户留在原处。
function focusAfterRemove(field: Element | null): HTMLElement | null {
  return field?.querySelector<HTMLElement>('[data-livecell-tag-remove], input:not([type=hidden])') ?? null
}

export const tagRemovePlugin: KxedPlugin = {
  name: 'kxed:tag-remove',
  setup(kxed) {
    let field: string | null = null
    const remember = (event: Event) => {
      const key = event.target instanceof Element ? event.target.closest(REMOVE) : null
      field = key && key === document.activeElement ? (key.closest('[data-livecell-field]')?.getAttribute('data-livecell-field') ?? null) : null
    }
    const lifetime = new AbortController()
    document.addEventListener('click', remember, { capture: true, signal: lifetime.signal })
    const disposeHook = kxed.hook('morph.updated', () => {
      if (!field) return
      const active = document.activeElement
      if (active && active !== document.body && active.isConnected) {
        if (!active.matches(REMOVE)) field = null
        return
      }
      const name = field
      field = null
      focusAfterRemove(document.querySelector(`[data-livecell-field="${CSS.escape(name)}"]`))?.focus()
    })
    const disposeDirective = kxed.directive('tag-remove', ['keydown'], (trigger, event, list) => {
      const key = event as KeyboardEvent
      if (key.key !== 'Backspace' || key.target !== trigger || key.defaultPrevented || key.altKey || key.ctrlKey || key.metaKey) return
      const remove = lastRemovable(document.getElementById(list))
      if (!remove) return
      key.preventDefault()
      remove.click()
    })
    return () => {
      lifetime.abort()
      disposeHook()
      disposeDirective()
    }
  },
}
