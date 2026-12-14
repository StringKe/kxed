import { describe, expect, it } from 'vitest'
import { Money, createI18n, createStateMachine } from '../src/index.js'

describe('Money', () => {
  it('基于 bigint 保持零浮点误差并支持 18 位小数、超大整数与五种舍入模式', () => {
    const a = Money.fromMajor('0.10', 'USD', 2)
    const b = Money.fromMajor('0.20', 'USD', 2)
    const sum = a.add(b)
    expect(sum.toDecimalString()).toBe('0.30')
    expect(sum.toWireString()).toBe('30')

    const eth = Money.fromMajor('12345678901234567890.123456789012345678', 'ETH', 18)
    expect(eth.toDecimalString()).toBe('12345678901234567890.123456789012345678')
    expect(eth.add(Money.fromMinor(1n, 'ETH', 18)).toDecimalString()).toBe(
      '12345678901234567890.123456789012345679',
    )

    const large = Money.fromWire('900719925474099312', 'USD', 2)
    expect(large.format({ locale: 'en-US' })).toBe('$9,007,199,254,740,993.12')
    expect(Money.fromMinor(105, 'USD', 2).mulRatio(1, 2, 'half-even').amount).toBe(52n)
    expect(Money.fromMinor(105, 'USD', 2).mulRatio(1, 2, 'half-up').amount).toBe(53n)
    expect(Money.fromMinor(-105, 'USD', 2).mulRatio(1, 2, 'floor').amount).toBe(-53n)
    expect(Money.fromMinor(-105, 'USD', 2).mulRatio(1, 2, 'ceil').amount).toBe(-52n)
    expect(Money.fromMinor(-105, 'USD', 2).mulRatio(1, 2, 'trunc').amount).toBe(-52n)

    expect(Money.fromMinor(1500, 'JPY', 0).format({ showSign: true })).toBe('+¥1,500')
    expect(Money.fromMinor(1200, 'USD', 2).format({ trimTrailingZeros: true })).toBe('$12')
    expect(Money.fromMinor(1234, 'USDT', 2).format()).toBe('12.34 USDT')
    expect(Money.fromMajor('-0.00', 'USD', 2).isZero()).toBe(true)

    expect(() => a.add(Money.fromMinor(1, 'EUR', 2))).toThrow(/currency mismatch/)
    expect(() => Money.fromMinor(Number.MAX_SAFE_INTEGER + 1, 'USD', 2)).toThrow(RangeError)
    expect(() => a.divInt(0)).toThrow(RangeError)
    expect(() => Money.fromMajor('1.234', 'USD', 2)).toThrow(RangeError)
  })
})

describe('StateMachine', () => {
  it('支持异步守卫、异常清理、钩子与防重入锁定', async () => {
    let releaseGuard!: (allowed: boolean) => void
    const trace: string[] = []
    const fsm = createStateMachine<'idle' | 'loading' | 'ready', 'start' | 'done' | 'fail'>({
      initial: 'idle',
      transitions: {
        idle: {
          start: {
            target: 'loading',
            guard: () =>
              new Promise<boolean>((resolve) => {
                releaseGuard = resolve
              }),
          },
          fail: {
            target: 'ready',
            guard: async () => {
              throw new Error('guard boom')
            },
          },
        },
        loading: { done: 'ready' },
      },
      onExit: { idle: () => { trace.push('exit:idle') } },
      onEnter: { loading: () => { trace.push('enter:loading') } },
    })

    expect(fsm.can('start')).toBe(true)
    expect(fsm.can('done')).toBe(false)

    const p1 = fsm.send('start')
    expect(fsm.transitioning()).toBe(true)
    expect(await fsm.send('start')).toEqual({ ok: false, state: 'idle', reason: 'busy' })

    releaseGuard(true)
    expect(await p1).toEqual({ ok: true, from: 'idle', to: 'loading' })
    expect(fsm.state()).toBe('loading')
    expect(trace).toEqual(['exit:idle', 'enter:loading'])

    expect(await fsm.send('done')).toEqual({ ok: true, from: 'loading', to: 'ready' })
    expect(await fsm.send('start')).toEqual({ ok: false, state: 'ready', reason: 'invalid_transition' })

    fsm.reset('idle')
    await expect(fsm.send('fail')).rejects.toThrow(/guard boom/)
    expect(fsm.transitioning()).toBe(false)
    expect(fsm.state()).toBe('idle')
    fsm.dispose()
  })
})

describe('createI18n', () => {
  it('支持参数插值、回退语言与 RTL 方向切换', () => {
    const i18n = createI18n({
      locale: 'zh-CN',
      fallbackLocale: 'en',
      messages: {
        'zh-CN': { welcome: '你好，{name}' },
        en: { welcome: 'Hello, {name}', onlyEn: 'Fallback' },
        ar: { welcome: 'مرحبا {name}' },
      },
    })

    expect(i18n.t('welcome', { name: 'kxed' })).toBe('你好，kxed')
    expect(i18n.t('onlyEn')).toBe('Fallback')
    expect(i18n.has('onlyEn')).toBe(true)
    expect(i18n.direction()).toBe('ltr')

    i18n.setLocale('ar-SA')
    expect(i18n.isRtl()).toBe(true)
    expect(i18n.direction()).toBe('rtl')
    expect(i18n.t('welcome', { name: 'Ali' })).toBe('مرحبا Ali')
    i18n.dispose()
  })
})
