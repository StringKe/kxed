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

export const cascaderPlugin: KxedPlugin = {
  name: 'kxed:cascader',
  setup(kxed) {
    return kxed.directive('cascader', ['click'], (root, event) => {
      if (!(event.target instanceof Element)) return
      const option = event.target.closest<HTMLElement>('[data-kxed-path]')
      if (!option || !root.contains(option) || option.getAttribute('aria-disabled') === 'true') return
      const check = event.target.closest<HTMLElement>('[data-kxed-check]')
      const request = cascaderRequest(root.dataset.livecellCascader ?? '', option.dataset, check?.dataset.kxedCheck)
      if (request) void kxed.request.batch(request).catch(() => {})
    })
  },
}
