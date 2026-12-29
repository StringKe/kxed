import type { KxedMutationRequest } from '#runtime/protocol/index'
import type { KxedPlugin } from '#runtime/behavior/contract'

// Cascader 的选项点击。展开是一次 `field:{name}:active` 更新，组件 event 能据此懒加载下一级；
// 选中是 $field.select，值由服务端渲染时算好放在 data-kxed-pick / data-kxed-check 上，两者同一请求送达。
export interface CascaderOptionData {
  kxedPath?: string
  kxedExpand?: string
  kxedPick?: string
}

export function cascaderRequest(target: string, option: CascaderOptionData, check?: string): KxedMutationRequest | null {
  if (!target) return null
  const updates: { path: string; value: unknown }[] = []
  const calls: { method: string; params: unknown[] }[] = []
  if (check !== undefined) calls.push({ method: '$field.select', params: [target, JSON.parse(check)] })
  else {
    if (option.kxedExpand !== undefined && option.kxedPath) updates.push({ path: 'field:' + target + ':active', value: JSON.parse(option.kxedPath) })
    if (option.kxedPick !== undefined) calls.push({ method: '$field.select', params: [target, JSON.parse(option.kxedPick)] })
  }
  return updates.length + calls.length === 0 ? null : { updates, calls }
}

// 搜索框没有高亮项时回车不选任何项；浮层打开时挡住外层表单的隐式提交。有高亮项的回车归 combobox。
function blockSubmit(search: Element, event: KeyboardEvent) {
  if (event.key !== 'Enter' || event.isComposing || event.keyCode === 229 || event.altKey || event.ctrlKey || event.metaKey) return
  if (search.classList.contains('kxed-options-search') && !search.hasAttribute('aria-activedescendant') && search.getAttribute('aria-expanded') !== 'false') event.preventDefault()
}

export const cascaderPlugin: KxedPlugin = {
  name: 'kxed:cascader',
  setup(kxed) {
    return kxed.directive('cascader', ['click', 'keydown', 'kxed-expand'], (root, event) => {
      if (!(event.target instanceof Element)) return
      if (event.type === 'keydown') return blockSubmit(event.target, event as KeyboardEvent)
      const option = event.target.closest<HTMLElement>('[data-kxed-path]')
      if (!option || !root.contains(option) || option.getAttribute('aria-disabled') === 'true') return
      const check = event.target.closest<HTMLElement>('[data-kxed-check]')
      // kxed-expand 是右方向键发来的只展开。
      const data = event.type === 'kxed-expand' ? { kxedPath: option.dataset.kxedPath, kxedExpand: '' } : option.dataset
      const request = cascaderRequest(root.dataset.livecellCascader ?? '', data, check?.dataset.kxedCheck)
      if (request) void kxed.request.batch(request).catch(() => {})
    })
  },
}
