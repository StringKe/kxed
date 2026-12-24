// @vitest-environment jsdom
import { render } from '@solidjs/web'
import { createSignal, flush } from 'solid-js'
import { afterEach, describe, expect, it } from 'vitest'
import { createFluentI18n, type MessageIndex, type MessageUpdateSource } from '../src/index.js'
import { FluentProvider, createSolidFluent, useFluent } from '../src/solid.js'

const digest = 'a'.repeat(64)
const index: MessageIndex = {
  format: 1,
  build: 7,
  minClientBuild: 0,
  locales: { en: { file: 'en.ftl', sha256: digest, size: 1 } },
}
const updates: MessageUpdateSource = {
  restore: async () => undefined,
  latest: async () => index,
  load: async () => 'cart = Basket: { $count }',
  commit: async () => {},
}

describe('Solid 插件', () => {
  let cleanup = () => {}
  afterEach(() => cleanup())

  it('参数、语言和云端文案变化都会更新界面，节点不重建', async () => {
    const i18n = createFluentI18n({
      locale: 'en',
      resources: {
        en: 'cart = { $count ->\n    [one] One item\n   *[other] { $count } items\n}',
        ur: 'cart = { $count } اشیاء',
      },
      updates,
    })
    const [count, setCount] = createSignal(1)
    const Cart = () => {
      const { t, dir, locale } = useFluent()
      return (
        <p dir={dir()} lang={locale()}>
          {t('cart', { count: count() })}
        </p>
      )
    }
    const host = document.createElement('div')
    cleanup = render(
      () => (
        <FluentProvider value={createSolidFluent(i18n)}>
          <Cart />
        </FluentProvider>
      ),
      host,
    )
    const node = host.querySelector('p')!
    expect(node.textContent).toBe('One item')

    flush(() => setCount(1200))
    expect(node.textContent).toBe('1,200 items')

    await i18n.setLocale('ur')
    expect([node.dir, node.lang]).toEqual(['rtl', 'ur'])
    expect(node.textContent).toContain('اشیاء')

    await i18n.setLocale('en')
    await i18n.updateMessages()
    expect(node.textContent).toBe('Basket: 1,200')
    expect(host.querySelector('p')).toBe(node)
  })

  it('卸载后不再跟踪', async () => {
    const i18n = createFluentI18n({ locale: 'en', resources: { en: 'a = A', hi: 'a = B' } })
    let reads = 0
    const host = document.createElement('div')
    const unmount = render(() => {
      const fluent = createSolidFluent(i18n)
      return <p>{(reads++, fluent.t('a'))}</p>
    }, host)
    unmount()
    const before = reads
    await i18n.setLocale('hi')
    expect(reads).toBe(before)
  })
})
