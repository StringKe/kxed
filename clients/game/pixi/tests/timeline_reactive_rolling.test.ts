import { Container } from 'pixi.js'
import { createEffect, createSignal, flush, onCleanup } from 'solid-js'
import { describe, expect, it } from 'vitest'
import {
  createRollingNumber,
  createSceneRoot,
  createTimelineController,
  type BitmapTextLike,
} from '../src/index.js'

describe('TimelineController', () => {
  it('统一设置 Turbo 倍速并支持 skipAll 一键收口终态', () => {
    const controller = createTimelineController()
    const stateA = { x: 0 }
    const stateB = { alpha: 0 }
    let completedA = false
    let completedB = false

    const tlA = controller.create({
      paused: true,
      onComplete: () => {
        completedA = true
      },
    })
    tlA.to(stateA, { x: 100, duration: 1 })

    controller.setTimeScale(2.5)
    expect(controller.getTimeScale()).toBe(2.5)
    expect(controller.timeScale()).toBe(2.5)
    expect(tlA.timeScale()).toBe(2.5)

    const tlB = controller.create({
      paused: true,
      onComplete: () => {
        completedB = true
      },
    })
    tlB.to(stateB, { alpha: 1, duration: 2 })
    expect(tlB.timeScale()).toBe(2.5)
    expect(controller.activeCount).toBe(2)

    controller.skipAll()
    expect(stateA.x).toBe(100)
    expect(stateB.alpha).toBe(1)
    expect(completedA).toBe(true)
    expect(completedB).toBe(true)
    expect(controller.activeCount).toBe(0)

    controller.dispose()
  })

  it('校验非法倍率并在 killAll 时销毁全部时间轴', () => {
    const controller = createTimelineController()
    expect(() => controller.setTimeScale(0)).toThrow(RangeError)
    expect(() => controller.setTimeScale(-1)).toThrow(RangeError)

    const target = { v: 0 }
    const tl = controller.create({ paused: true })
    tl.to(target, { v: 10, duration: 1 })
    expect(controller.activeCount).toBe(1)

    controller.killAll()
    expect(controller.activeCount).toBe(0)
    controller.dispose()
  })
})

describe('createSceneRoot', () => {
  it('容器销毁时自动 dispose 全部 createEffect 与 onCleanup', () => {
    const container = new Container()
    const [count, setCount] = createSignal(1)
    const seen: number[] = []
    let cleaned = false

    const handle = createSceneRoot(container, () => {
      createEffect(
        () => count(),
        (value) => {
          seen.push(value)
        },
      )
      onCleanup(() => {
        cleaned = true
      })
      return 'mounted'
    })
    flush()

    expect(handle.value).toBe('mounted')
    expect(handle.isDisposed()).toBe(false)
    expect(seen).toEqual([1])

    flush(() => setCount(2))
    expect(seen).toEqual([1, 2])

    container.destroy()
    expect(handle.isDisposed()).toBe(true)
    expect(cleaned).toBe(true)

    flush(() => setCount(3))
    expect(seen).toEqual([1, 2])
  })

  it('对已销毁的容器立即清理且手动 dispose 幂等', () => {
    const container = new Container()
    container.destroy()

    let cleanedCount = 0
    const handle = createSceneRoot(container, () => {
      onCleanup(() => {
        cleanedCount += 1
      })
    })

    expect(handle.isDisposed()).toBe(true)
    expect(cleanedCount).toBe(1)

    handle.dispose()
    expect(cleanedCount).toBe(1)
  })
})

describe('RollingNumber', () => {
  it('支持 bigint/整数默认格式化、自定义货币 formatter 及 skip/destroy 收口', async () => {
    const usdFormatter = new Intl.NumberFormat('en-US', {
      style: 'currency',
      currency: 'USD',
    })
    const view: BitmapTextLike = { text: '' }
    const controller = createTimelineController()
    const roller = createRollingNumber({
      target: view,
      initialValue: 1000n,
      formatter: (value) => usdFormatter.format(Number(value) / 100),
      timelineController: controller,
    })

    expect(view.text).toBe('$10.00')
    expect(roller.value).toBe(1000n)

    const promise = roller.rollTo(25050n, { duration: 1 })
    roller.skip()
    await promise

    expect(view.text).toBe('$250.50')
    expect(roller.value).toBe(25050n)

    const plainView: BitmapTextLike = { text: '' }
    const plainRoller = createRollingNumber({
      target: plainView,
      initialValue: 7n,
      timelineController: controller,
    })
    expect(plainView.text).toBe('7')

    plainRoller.setImmediate(42)
    expect(plainView.text).toBe('42')
    expect(plainRoller.value).toBe(42)

    await plainRoller.rollTo(123456n, { duration: 0 })
    expect(plainView.text).toBe('123456')
    expect(plainRoller.value).toBe(123456n)

    const pending = roller.rollTo(100, { duration: 2 })
    expect(controller.activeCount).toBe(1)
    roller.destroy()
    await pending
    expect(controller.activeCount).toBe(0)

    plainRoller.destroy()
    controller.dispose()
  })
})
