import { describe, expect, it } from 'vitest'
import {
  AudioController,
  createAudioController,
  type AudioBackendAdapter,
  type AudioUnlockOptions,
  type GestureUnlockEvent,
  type GestureUnlockTarget,
} from '../src/index.js'

interface Deferred<T> {
  promise: Promise<T>
  resolve: (value: T) => void
  reject: (reason?: unknown) => void
}

function createDeferred<T>(): Deferred<T> {
  let resolve!: (value: T) => void
  let reject!: (reason?: unknown) => void
  const promise = new Promise<T>((res, rej) => {
    resolve = res
    reject = rej
  })
  return { promise, resolve, reject }
}

async function flushMicrotasks(rounds = 6): Promise<void> {
  for (let i = 0; i < rounds; i += 1) {
    await Promise.resolve()
  }
}

function createPendingBackend() {
  const pending: Array<Deferred<boolean>> = []
  let attempts = 0
  let running = false
  const backend: AudioBackendAdapter = {
    play() {},
    setMasterGain() {},
    setTrackGain() {},
    isUnlocked: () => running,
    unlock() {
      attempts += 1
      const d = createDeferred<boolean>()
      pending.push(d)
      return d.promise
    },
  }
  return {
    backend,
    pending,
    get attempts() {
      return attempts
    },
    setRunning(next: boolean) {
      running = next
    },
  }
}

function createEventTargetHost(): EventTarget & GestureUnlockTarget {
  return new EventTarget() as EventTarget & GestureUnlockTarget
}

function makeEvent<T extends object>(type: string, props: T = {} as T): Event & T {
  return Object.assign(new Event(type), props)
}

describe('AudioController 键盘长按 repeat 过滤与托管/主动共享手势去重', () => {
  it('托管 keydown 忽略 repeat=true，长按不触发也不重启挂起解锁，重新按键立即重启', async () => {
    const mock = createPendingBackend()
    const audio = createAudioController({ backend: mock.backend, autoSuspendOnHidden: false })
    const canvas = createEventTargetHost()
    audio.bindGestureUnlock(canvas, { capture: true })

    canvas.dispatchEvent(makeEvent('keydown', { repeat: true }))
    expect(mock.attempts).toBe(0)
    expect(audio.state.unlockState).toBe('locked')

    canvas.dispatchEvent(makeEvent('keydown', { repeat: false }))
    expect(mock.attempts).toBe(1)
    expect(audio.state.unlockState).toBe('unlocking')

    canvas.dispatchEvent(makeEvent('keydown', { repeat: true }))
    canvas.dispatchEvent(makeEvent('keydown', { repeat: true }))
    expect(mock.attempts).toBe(1)

    canvas.dispatchEvent(makeEvent('keydown', { repeat: false }))
    expect(mock.attempts).toBe(2)

    mock.setRunning(true)
    mock.pending[1]?.resolve(true)
    mock.pending[0]?.resolve(false)
    await flushMicrotasks()
    expect(audio.state.unlockState).toBe('unlocked')
    audio.dispose()
  })

  it('同一次触摸抬起中，托管先主动后与主动先托管后都只调用一次 backend.unlock，下一次触摸立即重启', async () => {
    for (const order of ['managed-first', 'active-first'] as const) {
      let clockMs = 1_000
      const mock = createPendingBackend()
      const audio = createAudioController({
        backend: mock.backend,
        autoSuspendOnHidden: false,
        gestureUnlock: { now: () => clockMs },
      })
      const canvas = createEventTargetHost()
      audio.bindGestureUnlock(canvas, { capture: true })

      canvas.dispatchEvent(makeEvent('pointerdown', { pointerType: 'touch' }))
      const up1 = makeEvent('pointerup', { pointerType: 'touch' })
      if (order === 'managed-first') {
        canvas.dispatchEvent(up1)
        void audio.unlock({ restartIfPending: true, gesture: up1 })
      } else {
        void audio.unlock({ restartIfPending: true, gesture: up1 })
        canvas.dispatchEvent(up1)
      }
      clockMs += 5
      canvas.dispatchEvent(makeEvent('touchend'))
      clockMs += 5
      canvas.dispatchEvent(makeEvent('click'))
      expect(mock.attempts).toBe(1)

      // 下一次真实触摸（含同手势主动调用）应立即重启且仍只多调一次。
      clockMs += 10
      canvas.dispatchEvent(makeEvent('pointerdown', { pointerType: 'touch' }))
      const up2 = makeEvent('pointerup', { pointerType: 'touch' })
      if (order === 'managed-first') {
        canvas.dispatchEvent(up2)
        void audio.unlock({ restartIfPending: true, gesture: up2 })
      } else {
        void audio.unlock({ restartIfPending: true, gesture: up2 })
        canvas.dispatchEvent(up2)
      }
      canvas.dispatchEvent(makeEvent('touchend'))
      expect(mock.attempts).toBe(2)

      mock.setRunning(true)
      mock.pending[1]?.resolve(true)
      await flushMicrotasks()
      expect(audio.state.unlockState).toBe('unlocked')
      audio.dispose()
    }
  })

  it('旧触屏按 TouchEvent.changedTouches 里的同一个 Touch 对象与主动 unlock 双向去重，下一次触摸可重启', async () => {
    for (const order of ['managed-first', 'active-first'] as const) {
      let clockMs = 2_000
      const mock = createPendingBackend()
      const audio = createAudioController({
        backend: mock.backend,
        autoSuspendOnHidden: false,
        gestureUnlock: { now: () => clockMs },
      })
      const canvas = createEventTargetHost()
      audio.bindGestureUnlock(canvas, { capture: true })

      const touch1 = { identifier: 1 }
      const touchEnd1 = makeEvent('touchend', { changedTouches: [touch1] })
      if (order === 'managed-first') {
        canvas.dispatchEvent(touchEnd1)
        void audio.unlock({ restartIfPending: true, gesture: touch1 })
      } else {
        void audio.unlock({ restartIfPending: true, gesture: touch1 })
        canvas.dispatchEvent(touchEnd1)
      }
      clockMs += 10
      canvas.dispatchEvent(makeEvent('click'))
      expect(mock.attempts).toBe(1)

      // 下一次旧触屏抬起使用新 Touch 对象，必须立即重启且再次双向去重。
      clockMs += 20
      const touch2 = { identifier: 2 }
      const touchEnd2 = makeEvent('touchend', { changedTouches: [touch2] })
      if (order === 'managed-first') {
        canvas.dispatchEvent(touchEnd2)
        void audio.unlock({ restartIfPending: true, gesture: touch2 })
      } else {
        void audio.unlock({ restartIfPending: true, gesture: touch2 })
        canvas.dispatchEvent(touchEnd2)
      }
      expect(mock.attempts).toBe(2)

      mock.setRunning(true)
      mock.pending[1]?.resolve(true)
      await flushMicrotasks()
      expect(audio.state.unlockState).toBe('unlocked')
      audio.dispose()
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
