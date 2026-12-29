import type { KxedPlugin } from '#runtime/behavior/contract'
import { announce } from '#runtime/ui/announce'
import { transferredText } from '#runtime/ui/announce-results'

// Transfer 的勾选只在浏览器里：这里维护全选半选、计数与移动按钮，移动时读根节点上服务端渲染的 data-kxed-value 算出完整新数组，经 $field.select 整组写回，服务端规则再校验每个 id。
export function transferNext(current: string[], picked: string[], direction: string) {
  if (direction === 'target') return current.concat(picked.filter((id, index) => !current.includes(id) && picked.indexOf(id) === index))
  return current.filter((id) => !picked.includes(id))
}

function items(panel: Element) {
  return Array.from(panel.querySelectorAll<HTMLInputElement>('input[data-kxed-transfer-item]')).filter((input) => {
    const row = input.closest('li')
    return !input.disabled && !(row instanceof HTMLElement && row.style.display === 'none')
  })
}

function sync(root: HTMLElement, panel: HTMLElement) {
  const enabled = items(panel)
  const checked = enabled.filter((input) => input.checked).length
  const all = panel.querySelector<HTMLInputElement>('input[data-kxed-transfer-all]')
  if (all) {
    all.checked = checked > 0 && checked === enabled.length
    all.indeterminate = checked > 0 && checked < enabled.length
  }
  const count = panel.querySelector<HTMLElement>('[data-kxed-transfer-count]')
  if (count) {
    const total = count.dataset.kxedTransferCount || '0'
    count.textContent = checked > 0 ? checked + '/' + total : total
  }
  const to = panel.dataset.kxedSide === 'source' ? 'target' : 'source'
  const move = root.querySelector<HTMLButtonElement>('[data-kxed-transfer-move="' + to + '"]')
  if (move) move.disabled = checked === 0
}

function syncRoot(root: HTMLElement) {
  for (const panel of Array.from(root.querySelectorAll<HTMLElement>('[data-kxed-side]'))) sync(root, panel)
}

function currentValue(root: HTMLElement) {
  try {
    const value: unknown = JSON.parse(root.dataset.kxedValue ?? '[]')
    return Array.isArray(value) ? value.map(String) : []
  } catch {
    return []
  }
}

export const transferPlugin: KxedPlugin = {
  name: 'kxed:transfer',
  setup(kxed) {
    const disposeEvents = kxed.directive('transfer', ['change', 'click'], (root, event) => {
      const target = event.target
      if (!(target instanceof Element)) return
      const panel = target.closest<HTMLElement>('[data-kxed-side]')
      if (event.type === 'change' && panel && target instanceof HTMLInputElement) {
        if (target.hasAttribute('data-kxed-transfer-all')) for (const input of items(panel)) input.checked = target.checked
        sync(root, panel)
        return
      }
      const move = target.closest<HTMLButtonElement>('[data-kxed-transfer-move]')
      if (event.type !== 'click' || !move || move.disabled) return
      const direction = move.dataset.kxedTransferMove ?? ''
      const from = root.querySelector<HTMLElement>('[data-kxed-side="' + (direction === 'target' ? 'source' : 'target') + '"]')
      const picked = from
        ? items(from)
            .filter((input) => input.checked)
            .map((input) => input.value)
        : []
      if (picked.length === 0) return
      move.disabled = true
      void kxed.request.call('$field.select', [root.dataset.livecellTransfer ?? '', transferNext(currentValue(root), picked, direction)]).then(
        () => announce(transferredText(picked.length, root)),
        () => {},
      )
    })
    const disposeMorph = kxed.hook('morph.updated', (detail) => {
      const element = (detail as { element?: Element } | undefined)?.element
      if (!element) return
      for (const root of Array.from(element.querySelectorAll<HTMLElement>('[data-livecell-transfer]'))) syncRoot(root)
    })
    return () => {
      disposeEvents()
      disposeMorph()
    }
  },
}
