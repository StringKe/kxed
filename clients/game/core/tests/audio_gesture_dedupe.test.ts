import { describe, expect, it } from 'vitest'
import {
  AudioController,
  createAudioController,
  type AudioUnlockOptions,
  type GestureUnlockEvent,
  type GestureUnlockTarget,
} from '../src/index.js'
import { createPendingBackend, flushMicrotasks } from './audio_fixture.js'

function createEventTargetHost(): EventTarget & GestureUnlockTarget {
  return new EventTarget() as EventTarget & GestureUnlockTarget
}

function makeEvent<T extends object>(type: string, props: T = {} as T): Event & T {
  return Object.assign(new Event(type), props)
}

describe('AudioController 键盘长按 repeat 过滤与托管/主动共享手势去重', () => {
  it('托管 keydown 忽略 repeat=true，长按不触发也不重启挂起解锁，重新按键立即重启', async () => {
    for (let mask = 0; mask < 32; mask++) {
      const mock = createPendingBackend()
      const audio = createAudioController({ backend: mock.backend, autoSuspendOnHidden: false })
      const canvas = createEventTargetHost()
      audio.bindGestureUnlock(canvas, { capture: true })
      let presses = 0
      for (let i = 0; i < 5; i++) {
        const repeat = Boolean(mask & (1 << i))
        canvas.dispatchEvent(makeEvent('keydown', { repeat }))
        if (!repeat) presses++
        expect(mock.attempts, `长按掩码 ${mask}，第 ${i + 1} 次按键`).toBe(presses)
        expect(audio.state.unlockState).toBe(presses ? 'unlocking' : 'locked')
      }
      mock.setRunning(true)
      for (let i = presses - 1; i >= 0; i--) mock.pending[i]!.resolve(i === presses - 1)
      await flushMicrotasks()
      expect(audio.state.unlockState).toBe(presses ? 'unlocked' : 'locked')
      audio.dispose()
    }
  })

  it('触摸抬起时无论托管与主动解锁谁先触发，指针事件和旧触屏 Touch 都只解锁一次', async () => {
    for (const pointer of [true, false]) {
      for (const count of [2, 3, 4]) {
        for (let order = 0; order < 1 << count; order++) {
          let clockMs = pointer ? 1_000 : 2_000
          const mock = createPendingBackend()
          const audio = createAudioController({
            backend: mock.backend,
            autoSuspendOnHidden: false,
            gestureUnlock: { now: () => clockMs },
          })
          const canvas = createEventTargetHost()
          audio.bindGestureUnlock(canvas, { capture: true })
          for (let i = 0; i < count; i++) {
            const touch = { identifier: i + 1 }
            if (pointer) canvas.dispatchEvent(makeEvent('pointerdown', { pointerType: 'touch' }))
            const event = pointer
              ? makeEvent('pointerup', { pointerType: 'touch' })
              : makeEvent('touchend', { changedTouches: [touch] })
            const active = () => audio.unlock({ restartIfPending: true, gesture: pointer ? event : touch })
            const managedFirst = (order & (1 << i)) === 0
            if (managedFirst) canvas.dispatchEvent(event)
            void active()
            if (!managedFirst) canvas.dispatchEvent(event)
            if (pointer) {
              if (i + 1 < count) clockMs += 5
              canvas.dispatchEvent(makeEvent('touchend'))
            }
            if (i + 1 < count) {
              clockMs += pointer ? 5 : 10
              canvas.dispatchEvent(makeEvent('click'))
              clockMs += pointer ? 10 : 20
            }
            expect(mock.attempts, `指针模式 ${pointer}，触发顺序 ${order}`).toBe(i + 1)
          }
          mock.setRunning(true)
          mock.pending.at(-1)!.resolve(true)
          await flushMicrotasks()
          expect(audio.state.unlockState).toBe('unlocked')
          audio.dispose()
        }
      }
    }
  })

  it('鼠标按下、笔抬起、真实 keydown 与包装 nativeEvent 双向共享去重', () => {
    let clockMs = 3_000
    const mock = createPendingBackend()
    const audio = createAudioController({
      backend: mock.backend,
      autoSuspendOnHidden: false,
      gestureUnlock: { now: () => clockMs },
    })
    const canvas = createEventTargetHost()
    audio.bindGestureUnlock(canvas, { capture: true })

    // 鼠标长按超过去重窗后松手，按钮透传 pointerdown 原生事件仍去重，合成 click 也去重。
    const mouseDown = makeEvent('pointerdown', { pointerType: 'mouse' })
    canvas.dispatchEvent(mouseDown)
    clockMs += 800
    canvas.dispatchEvent(makeEvent('pointerup', { pointerType: 'mouse' }))
    void audio.unlock({ restartIfPending: true, gesture: mouseDown })
    clockMs += 5
    canvas.dispatchEvent(makeEvent('click'))
    expect(mock.attempts).toBe(1)

    // 笔抬起：主动透传 Pixi 风格包装事件（含 nativeEvent）在前，画布监听在后。
    clockMs += 20
    const penUp = makeEvent('pointerup', { pointerType: 'pen' })
    void audio.unlock({ restartIfPending: true, gesture: { type: 'pointertap', nativeEvent: penUp } })
    canvas.dispatchEvent(penUp)
    clockMs += 5
    canvas.dispatchEvent(makeEvent('click'))
    expect(mock.attempts).toBe(2)

    // 真实 keydown：托管先、主动后与主动先、托管后均只调一次。
    const key1 = makeEvent('keydown', { repeat: false })
    canvas.dispatchEvent(key1)
    void audio.unlock({ restartIfPending: true, gesture: key1 })
    expect(mock.attempts).toBe(3)

    const key2 = makeEvent('keydown', { repeat: false })
    void audio.unlock({ restartIfPending: true, gesture: key2 })
    canvas.dispatchEvent(key2)
    expect(mock.attempts).toBe(4)

    audio.dispose()
  })

  it('自定义字符串/symbol 标识可去重且换标识立即重启；无标识旧调用行为保持不变；子类先拦截后开启时仍可解锁', () => {
    const mock = createPendingBackend()
    const audio = createAudioController({ backend: mock.backend, autoSuspendOnHidden: false })

    // 1. 不带 gesture 的旧调用：默认并发幂等复用，传 restartIfPending 立即重启。
    void audio.unlock()
    void audio.unlock()
    expect(mock.attempts).toBe(1)
    void audio.unlock({ restartIfPending: true })
    expect(mock.attempts).toBe(2)

    // 2. 自定义标识：相同标识不重启，新标识立即重启。
    const sym = Symbol('tap')
    void audio.unlock({ restartIfPending: true, gesture: 'btn-1' })
    void audio.unlock({ restartIfPending: true, gesture: 'btn-1' })
    expect(mock.attempts).toBe(3)
    void audio.unlock({ restartIfPending: true, gesture: sym })
    void audio.unlock({ restartIfPending: true, gesture: sym })
    expect(mock.attempts).toBe(4)
    audio.dispose()

    // 3. 子类覆写 unlock 先因全轨静音拦下托管触发，同一次点击的开关取消静音后再主动解锁不得被误去重。
    const gated = createPendingBackend()
    let allowed = false
    class GatedAudio extends AudioController {
      override unlock(options?: AudioUnlockOptions): Promise<boolean> {
        if (!allowed) return Promise.resolve(false)
        return super.unlock(options)
      }
    }
    const gatedAudio = new GatedAudio({ backend: gated.backend, autoSuspendOnHidden: false })
    const canvas = createEventTargetHost()
    gatedAudio.bindGestureUnlock(canvas, { capture: true })

    const tapUp: GestureUnlockEvent & Event = makeEvent('pointerup', { pointerType: 'touch' })
    canvas.dispatchEvent(tapUp)
    expect(gated.attempts).toBe(0)

    allowed = true
    void gatedAudio.unlock({ restartIfPending: true, gesture: tapUp })
    expect(gated.attempts).toBe(1)
    canvas.dispatchEvent(makeEvent('touchend'))
    expect(gated.attempts).toBe(1)
    gatedAudio.dispose()
  })

  it('Enter 的 keydown 与随后合成的 click 只触发一次', () => {
    const mock = createPendingBackend()
    const audio = createAudioController({ backend: mock.backend, autoSuspendOnHidden: false })
    const canvas = createEventTargetHost()
    audio.bindGestureUnlock(canvas)

    canvas.dispatchEvent(makeEvent('keydown', { key: 'Enter', repeat: false }))
    canvas.dispatchEvent(makeEvent('click'))
    expect(mock.attempts).toBe(1)
    audio.dispose()
  })
})
