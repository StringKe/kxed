import type { KxedPlugin } from '#runtime/behavior/contract'

const PAT_GROUP_TOGGLE = '[data-kxed-pat-group-toggle]'
const PAT_GROUP_SCOPE = '.kxed-fly-pat-ability-group, .kxed-fly-pat-abilities'
const PAT_ABILITY_BOX = 'input[type="checkbox"][name="abilities"]'

// 访问令牌权限表单的整组勾选：按钮切换整组，文字与按下态随组内勾选情况更新。
export const patAbilitiesPlugin: KxedPlugin = {
  name: 'kxed:pat-abilities',
  setup(kxed) {
    const dispose = kxed.hook('morph.updated', (detail) => syncPatGroupToggles((detail as { element?: Element } | undefined)?.element || document))
    document.addEventListener('click', handlePatGroupToggle)
    document.addEventListener('change', syncPatGroupToggleFromEvent)
    syncPatGroupToggles(document)
    return () => {
      dispose()
      document.removeEventListener('click', handlePatGroupToggle)
      document.removeEventListener('change', syncPatGroupToggleFromEvent)
    }
  },
}

function syncPatGroupToggles(scope: ParentNode) {
  scope.querySelectorAll<HTMLElement>(PAT_GROUP_TOGGLE).forEach(syncPatGroupToggleLabel)
}

function patGroupCheckboxes(container: Element): HTMLInputElement[] {
  return Array.from(container.querySelectorAll<HTMLInputElement>(PAT_ABILITY_BOX)).filter((box) => !box.disabled)
}

function syncPatGroupToggleLabel(button: HTMLElement) {
  const container = button.closest(PAT_GROUP_SCOPE)
  if (!container) return
  const boxes = patGroupCheckboxes(container)
  const allChecked = boxes.length > 0 && boxes.every((box) => box.checked)
  const nextLabel = allChecked ? button.dataset.labelDeselectAll : button.dataset.labelSelectAll
  if (nextLabel && button.textContent !== nextLabel) button.textContent = nextLabel
  button.setAttribute('aria-pressed', allChecked ? 'true' : 'false')
}

function handlePatGroupToggle(event: Event) {
  const target = event.target instanceof Element ? event.target.closest<HTMLElement>(PAT_GROUP_TOGGLE) : null
  if (!target || target.hasAttribute('disabled')) return
  const container = target.closest(PAT_GROUP_SCOPE)
  if (!container) return
  const boxes = patGroupCheckboxes(container)
  if (boxes.length === 0) return
  const nextChecked = !boxes.every((box) => box.checked)
  for (const box of boxes) {
    if (box.checked !== nextChecked) {
      box.checked = nextChecked
      box.dispatchEvent(new Event('change', { bubbles: true }))
    }
  }
  syncPatGroupToggleLabel(target)
}

function syncPatGroupToggleFromEvent(event: Event) {
  const target = event.target
  if (!(target instanceof HTMLInputElement) || !target.matches(PAT_ABILITY_BOX)) return
  const container = target.closest(PAT_GROUP_SCOPE)
  if (!container) return
  const toggle = container.querySelector<HTMLElement>(PAT_GROUP_TOGGLE)
  if (toggle) syncPatGroupToggleLabel(toggle)
}
