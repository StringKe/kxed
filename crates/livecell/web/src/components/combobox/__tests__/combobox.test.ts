import { expect, it, vi } from 'vite-plus/test'
import { fake } from '#tests/fake'
import type { KxedBrowser, KxedDirectiveHandler, KxedDispose } from '#runtime/behavior/contract'
import { comboboxPlugin } from '../combobox'

function fakeNode(id: string, extra: { base?: object; methods?: object } = {}) {
  const attributes = new Map<string, string>()
  const dataset: Record<string, string> = {}
  return Object.assign(extra.base ?? {}, {
    id,
    hidden: false,
    style: { display: '' },
    dataset,
    getAttribute: (name: string) => (attributes.has(name) ? attributes.get(name) : null),
    setAttribute: (name: string, value: unknown) => attributes.set(name, String(value)),
    removeAttribute: (name: string) => attributes.delete(name),
    hasAttribute: (name: string) => attributes.has(name),
    closest: () => null,
    querySelector: () => null,
    querySelectorAll: () => [],
    ...extra.methods,
  })
}

it('combobox 只在 x-show 让面板可见时用 Enter 选中', () => {
  class FakeInput {}
  vi.stubGlobal('HTMLInputElement', FakeInput)
  vi.stubGlobal('HTMLTextAreaElement', class {})
  const clicks: string[] = []
  const option = fakeNode('city-listbox-0', { methods: { click: () => clicks.push('city-listbox-0') } })
  const popup = fakeNode('city-listbox', {
    methods: {
      contains: (node: unknown) => node === option,
      querySelectorAll: (selector: string) => (selector === '[role="option"]' ? [option] : []),
    },
  })
  const control = fakeNode('city', { base: new FakeInput() })
  control.dataset.livecellCombobox = 'city-listbox'
  const nodes = { city: control, 'city-listbox': popup, 'city-listbox-0': option }
  const byId: Record<string, ReturnType<typeof fakeNode>> = nodes
  vi.stubGlobal('document', { getElementById: (id: string) => byId[id] ?? null })
  let keydown: KxedDirectiveHandler
  // setup 的返回类型含 void，这个插件总是返回注销函数，用例随后调用它。
  const dispose = comboboxPlugin.setup(
    fake<KxedBrowser>({
      directive: (_name: string, _events: string[], callback: KxedDirectiveHandler) => ((keydown = callback), () => {}),
      hook: () => () => {},
    }),
  ) as KxedDispose
  const press = (key: string) => {
    let prevented = false
    keydown(fake<HTMLElement>(control), fake<KeyboardEvent>({ key, defaultPrevented: false, preventDefault: () => (prevented = true) }), '')
    return prevented
  }

  expect(press('ArrowDown')).toBe(true)
  expect(control.getAttribute('aria-activedescendant')).toBe('city-listbox-0')
  popup.style.display = 'none'
  expect(press('Enter'), 'x-show 收起的面板把 Enter 留给输入框').toBe(false)
  expect(clicks).toStrictEqual([])
  popup.style.display = ''
  expect(press('Enter')).toBe(true)
  expect(clicks).toStrictEqual(['city-listbox-0'])
  dispose()
  vi.unstubAllGlobals()
})
