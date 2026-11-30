import { createEffect, createRoot } from 'solid-js'
import { describe, expect, it } from 'vitest'
import { createI18n } from '../src/index.js'

describe('createI18n', () => {
  it('interpolates parameters, switches locale reactively, and computes RTL signals', () => {
    const i18n = createI18n({
      locale: 'en-US',
      fallbackLocale: 'en',
      messages: {
        en: {
          greeting: 'Hello, {name}!',
          score: 'Points: {value}',
        },
        'zh-CN': {
          greeting: '你好，{name}！',
        },
        ar: {
          greeting: 'مرحبا {name}',
        },
      },
    })

    const directions: string[] = []
    const stopEffect = createRoot((dispose) => {
      createEffect(() => {
        directions.push(i18n.direction())
      })
      return dispose
    })

    expect(i18n.t('greeting', { name: 'Ada' })).toBe('Hello, Ada!')
    expect(i18n.isRtl()).toBe(false)
    expect(i18n.direction()).toBe('ltr')

    i18n.setLocale('zh-CN')
    expect(i18n.t('greeting', { name: 'Ada' })).toBe('你好，Ada！')
    expect(i18n.t('score', { value: 42n })).toBe('Points: 42')
    expect(i18n.isRtl()).toBe(false)

    i18n.setLocale('ar-SA')
    expect(i18n.t('greeting', { name: 'Ada' })).toBe('مرحبا Ada')
    expect(i18n.isRtl()).toBe(true)
    expect(i18n.direction()).toBe('rtl')
    expect(directions).toEqual(['ltr', 'rtl'])

    i18n.addMessages('ar', { score: 'النقاط: {value}' })
    expect(i18n.t('score', { value: 99 })).toBe('النقاط: 99')
    expect(i18n.has('score')).toBe(true)
    expect(i18n.t('missing.key')).toBe('missing.key')

    stopEffect()
    i18n.dispose()
  })
})
