import { createGameI18n } from '@kxed/game-core'
import { BitmapText, Text } from 'pixi.js'
import { createSignal, flush } from 'solid-js'
import { describe, expect, it } from 'vitest'
import { bindFluentText } from '../src/index.js'

function createI18n() {
  return createGameI18n({
    initialLocale: 'en',
    applyDocumentAttributes: false,
    resources: {
      en: 'score = { $n ->\n    [one] One point\n   *[other] { $n } points\n}\nhint = Tap\n    to start!',
      hi: 'score = { $n } अंक',
      ur: 'score = { $n } پوائنٹس!\nhint = شروع\n    کریں!',
    },
  })
}

describe('bindFluentText', () => {
  it('参数和语言变化时原地更新，字体、行高与对齐跟着换', async () => {
    const i18n = createI18n()
    const [score, setScore] = createSignal(1)
    const label = new Text({ text: '', style: { fontSize: 20, letterSpacing: 2, align: 'left' } })
    bindFluentText(label, { i18n, key: 'score', args: () => ({ n: score() }) })
    expect(label.text).toBe('One point')
    expect([label.style.lineHeight, label.style.letterSpacing]).toEqual([29, 2])

    flush(() => setScore(1500))
    expect(label.text).toBe('1,500 points')

    await i18n.setLocale('hi')
    expect(label.text).toBe('1,500 अंक')
    expect(label.style.fontFamily).toContain('Devanagari')
    expect([label.style.lineHeight, label.style.letterSpacing, label.style.align]).toEqual([33, 0, 'left'])

    await i18n.setLocale('ur')
    expect(label.style.align).toBe('right')
    expect(label.text).toBe('\u2067\u20681,500\u2069 پوائنٹس!\u2069')

    await i18n.setLocale('en')
    expect([label.style.align, label.style.letterSpacing]).toEqual(['left', 2])
    label.destroy()
  })

  it('从右到左的多行文案逐行隔离', async () => {
    const i18n = createI18n()
    const label = new Text({ text: '' })
    bindFluentText(label, { i18n, key: 'hint' })
    await i18n.setLocale('ur')
    expect(label.text.split('\n').every((line) => line.startsWith('\u2067') && line.endsWith('\u2069'))).toBe(true)
    label.destroy()
  })

  it('位图文字不改字体，也不留隔离符', async () => {
    const i18n = createI18n()
    const label = new BitmapText({ text: '', style: { fontFamily: 'score-digits', fontSize: 20 } })
    bindFluentText(label, { i18n, key: 'score', args: { n: 2 } })
    await i18n.setLocale('ur')
    expect(label.text).toBe('2 پوائنٹس!')
    expect(label.style.fontFamily).toBe('score-digits')
    label.destroy()
  })

  it('节点销毁或主动解除后不再更新', async () => {
    const i18n = createI18n()
    const [score, setScore] = createSignal(2)
    let reads = 0
    const args = () => {
      reads += 1
      return { n: score() }
    }
    const destroyed = new Text({ text: '' })
    bindFluentText(destroyed, { i18n, key: 'score', args })
    const released = new Text({ text: '' })
    const handle = bindFluentText(released, { i18n, key: 'score', args })
    destroyed.destroy()
    handle.dispose()

    const before = reads
    flush(() => setScore(3))
    await i18n.setLocale('hi')
    expect(reads).toBe(before)
    expect(released.text).toBe('2 points')
    released.destroy()
  })
})
