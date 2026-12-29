import { watchAttributes } from '#runtime/behavior/watch-attributes'
import type { AlpineMagics, Component } from '#runtime/behavior/alpine'
import type { KxedBrowser, KxedThemeMode } from '#runtime/behavior/contract'

interface ThemeSwitchState {
  mode: KxedThemeMode
  labelRevision: number
  init(): void
  destroy(): void
  setMode(mode: KxedThemeMode): void
  modeLabel(button: HTMLElement): string
}

// 配色切换器：里面套着 kxedMenu，菜单项读写的是这一层的 mode，方法名因此不与菜单的重复。
export function themeSwitch(kxed: KxedBrowser): Component<ThemeSwitchState> {
  let self: ThemeSwitchState & AlpineMagics
  let labels: MutationObserver | undefined
  return {
    mode: kxed.theme.mode,
    labelRevision: 0,
    init() {
      self = this
      labels = watchAttributes(self.$el, ['data-kxed-label', 'data-kxed-light-label', 'data-kxed-dark-label', 'data-kxed-system-label'], () => {
        self.labelRevision += 1
      })
    },
    destroy() {
      labels?.disconnect()
    },
    setMode(mode) {
      self.mode = kxed.theme.set(mode)
    },
    // 应用可以只留部分档位，当前档位不在其中时读不带档位的名称。
    modeLabel(button) {
      void self.labelRevision
      return button.getAttribute(`data-kxed-${self.mode}-label`) ?? button.dataset.kxedLabel ?? ''
    },
  }
}
