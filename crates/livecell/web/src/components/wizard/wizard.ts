import type { KxedPlugin } from '#runtime/behavior/contract'

const WIZARD = '[data-livecell-wizard]'

const panelOf = (wizard: Element) => wizard.querySelector<HTMLElement>(':scope > [role=tabpanel]')

// 换步后把焦点交给新面板，读屏随之念出步骤名。只在焦点本来就在向导里或已经丢到 body 时移动：上一步与下一步到头会被删掉。
export const wizardPlugin: KxedPlugin = {
  name: 'kxed:wizard',
  setup(kxed) {
    let shown: { wizard: Element; panel: string }[] = []
    const disposeUpdating = kxed.hook('morph.updating', () => {
      const active = document.activeElement
      shown = Array.from(document.querySelectorAll(WIZARD))
        .filter((wizard) => active === document.body || wizard.contains(active))
        .map((wizard) => ({ wizard, panel: panelOf(wizard)?.id ?? '' }))
    })
    const disposeUpdated = kxed.hook('morph.updated', () => {
      for (const { wizard, panel } of shown) {
        const next = wizard.isConnected ? panelOf(wizard) : null
        if (next && panel && next.id !== panel) next.focus()
      }
      shown = []
    })
    return () => {
      disposeUpdating()
      disposeUpdated()
    }
  },
}
