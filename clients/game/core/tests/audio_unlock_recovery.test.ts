import { describe, expect, it } from 'vitest'
import {
  createAudioController,
  DEFAULT_POINTER_TRIGGERS,
  type AudioBackendAdapter,
  type GestureUnlockEvent,
} from '../src/index.js'
import {
  createDeferred, createGestureTarget, createPendingBackend, flushMicrotasks,
  GESTURE_EVENT_COUNT, permutations,
} from './audio_fixture.js'

describe('AudioController 解锁悬挂重启、同手势去重与指针触发配置', () => {
  it('手势解锁悬挂后，任意完成顺序下只有最后一次尝试决定状态和监听', async () => {
    const outcomes = ['success', 'refusal', 'error'] as const
    for (const attempts of [[0, 1], [0, 1, 2]]) {
      for (const order of permutations(attempts)) {
        for (let n = 0; n < outcomes.length ** attempts.length; n++) {
          const mock = createPendingBackend()
          const audio = createAudioController({ backend: mock.backend, autoSuspendOnHidden: false })
          const target = createGestureTarget()
          audio.bindGestureUnlock(target)
          for (const i of attempts) {
            target.dispatch('touchend', { type: 'touchend', isTrusted: true })
            if (i === 0) await flushMicrotasks()
            expect(mock.attempts).toBe(i + 1)
            expect(audio.state.unlockState).toBe('unlocking')
            expect(target.activeCount()).toBe(GESTURE_EVENT_COUNT)
          }
          let expected = 'unlocking'
          for (const i of order) {
            const outcome = outcomes[Math.floor(n / outcomes.length ** i) % outcomes.length]
            if (i === attempts.length - 1) {
              mock.setRunning(outcome === 'success')
              expected = outcome === 'success' ? 'unlocked' : 'locked'
            }
            if (outcome === 'error') mock.pending[i]!.reject(new Error('late refusal'))
            else mock.pending[i]!.resolve(outcome === 'success')
            await flushMicrotasks()
            expect(audio.state.unlockState, `完成顺序 ${order}，组合 ${n}，回调 ${i}`).toBe(expected)
            expect(target.activeCount()).toBe(expected === 'unlocked' ? 0 : GESTURE_EVENT_COUNT)
            if (expected === 'unlocking') {
              mock.setRunning(true)
              target.dispatch('touchend', { type: 'touchend' })
              expect(mock.attempts).toBe(attempts.length)
              mock.setRunning(false)
            }
          }
          audio.dispose()
          expect(target.activeCount()).toBe(0)
        }
      }
    }
  })

  it('直接并发解锁复用挂起请求，显式重启后旧结果不再生效', async () => {
    for (const callers of [2, 3, 8]) {
      for (const success of [false, true]) {
        const mock = createPendingBackend()
        const audio = createAudioController({ backend: mock.backend, autoSuspendOnHidden: false })
        const shared = Array.from({ length: callers }, () => audio.unlock())
        expect(mock.attempts).toBe(1)
        const latest = audio.unlock({ restartIfPending: true })
        expect(mock.attempts).toBe(2)
        mock.pending[0]!.resolve(!success)
        mock.pending[1]!.resolve(success)
        expect(await Promise.all(shared)).toEqual(Array(callers).fill(false))
        expect(await latest).toBe(success)
        expect(audio.state.unlockState).toBe(success ? 'unlocked' : 'locked')
        audio.dispose()
      }
    }
  })

  it('销毁后异步解锁回调不再写入音频状态', async () => {
    for (const result of [true, false, new Error('late after dispose')]) {
      const mock = createPendingBackend()
      const audio = createAudioController({ backend: mock.backend, autoSuspendOnHidden: false })
      const pending = audio.unlock()
      expect(audio.state.unlockState).toBe('unlocking')
      audio.dispose()
      if (result instanceof Error) mock.pending[0]!.reject(result)
      else mock.pending[0]!.resolve(result)
      await pending
      expect(audio.state.unlockState).toBe('unlocking')
    }
  })

  it('同一次手势的伴生事件与跨目标冒泡去重，不误重启挂起尝试，独立新手势正常重启', async () => {
    let clockMs = 1_000
    const mock = createPendingBackend()
    const audio = createAudioController({
      backend: mock.backend,
      autoSuspendOnHidden: false,
      gestureUnlock: { now: () => clockMs },
    })
    const canvas = createGestureTarget()
    const win = createGestureTarget()
    audio.bindGestureUnlock(canvas)
    audio.bindGestureUnlock(win)

    // 1. 同一 Event 实例冒泡跨两个目标：只触发 1 次。
    const sharedTouchEnd: GestureUnlockEvent = { type: 'touchend', isTrusted: true }
    canvas.dispatch('touchend', sharedTouchEnd)
    win.dispatch('touchend', sharedTouchEnd)
    expect(mock.attempts).toBe(1)

    // 2. 同一次触摸抬起的伴生 pointerup(touch) 与 click：均去重，不重启挂起中的尝试 1。
    clockMs += 5
    canvas.dispatch('pointerup', { type: 'pointerup', pointerType: 'touch', isTrusted: true })
    clockMs += 10
    canvas.dispatch('click', { type: 'click', isTrusted: true })
    expect(mock.attempts).toBe(1)

    // 3. 第二次触摸（新的 pointerdown(touch) + pointerup(touch) + touchend + click）：重启 1 次并去重其余伴生事件。
    clockMs += 20
    canvas.dispatch('pointerdown', { type: 'pointerdown', pointerType: 'touch', isTrusted: true })
    expect(mock.attempts).toBe(1)
    canvas.dispatch('pointerup', { type: 'pointerup', pointerType: 'touch', isTrusted: true })
    expect(mock.attempts).toBe(2)
    canvas.dispatch('touchend', { type: 'touchend', isTrusted: true })
    canvas.dispatch('click', { type: 'click', isTrusted: true })
    expect(mock.attempts).toBe(2)

    // 4. 鼠标长按超过 500ms 后松手产生的 click 仍视为同一次点击，不重复重启。
    clockMs += 20
    canvas.dispatch('pointerdown', { type: 'pointerdown', pointerType: 'mouse', isTrusted: true })
    expect(mock.attempts).toBe(3)
    clockMs += 2_000
    canvas.dispatch('pointerup', { type: 'pointerup', pointerType: 'mouse', isTrusted: true })
    expect(mock.attempts).toBe(3)
    clockMs += 5
    canvas.dispatch('click', { type: 'click', isTrusted: true })
    expect(mock.attempts).toBe(3)

    // 5. 超过伴生窗口后的独立 click 正常触发新手势重启。
    clockMs += 600
    canvas.dispatch('click', { type: 'click', isTrusted: true })
    expect(mock.attempts).toBe(4)

    mock.pending.at(-1)!.resolve(true)
    await flushMicrotasks()
    expect(audio.state.unlockState).toBe('unlocked')
    audio.dispose()
  })

  it('指针触发时机默认鼠标按下、触摸与笔抬起，并支持自定义配置、capture 与 requireTrusted', async () => {
    expect(DEFAULT_POINTER_TRIGGERS).toEqual({ mouse: 'down', touch: 'up', pen: 'up' })

    let attempts = 0
    const backend: AudioBackendAdapter = {
      play() {},
      setMasterGain() {},
      setTrackGain() {},
      isUnlocked: () => false,
      async unlock() {
        attempts += 1
        return false
      },
    }

    const audio = createAudioController({ backend, autoSuspendOnHidden: false })
    const target = createGestureTarget()
    const unbind = audio.bindGestureUnlock(target, { capture: true })

    expect(target.hasType('touchstart')).toBe(false)
    expect(target.hasType('touchend')).toBe(true)
    expect(target.hasType('pointerdown')).toBe(true)
    expect(target.hasType('pointerup')).toBe(true)
    expect(target.lastAddOptions).toEqual({ passive: true, capture: true })

    target.dispatch('pointerdown', { type: 'pointerdown', pointerType: 'touch' })
    target.dispatch('pointerdown', { type: 'pointerdown', pointerType: 'pen' })
    expect(attempts).toBe(0)

    target.dispatch('pointerup', { type: 'pointerup', pointerType: 'pen' })
    await flushMicrotasks()
    expect(attempts).toBe(1)

    target.dispatch('pointerup', { type: 'pointerup', pointerType: 'touch' })
    await flushMicrotasks()
    expect(attempts).toBe(2)

    target.dispatch('pointerdown', { type: 'pointerdown', pointerType: 'mouse' })
    await flushMicrotasks()
    expect(attempts).toBe(3)

    target.dispatch('pointerup', { type: 'pointerup', pointerType: 'mouse' })
    expect(attempts).toBe(3)

    target.dispatch('touchend', { type: 'touchend' })
    await flushMicrotasks()
    expect(attempts).toBe(4)

    unbind()
    expect(target.activeCount()).toBe(0)
    expect(target.lastRemoveOptions).toEqual({ capture: true })
    audio.dispose()

    // 自定义配置：鼠标抬起、触摸按下、笔双阶段，并启用 requireTrusted。
    let customAttempts = 0
    const customAudio = createAudioController({
      backend: {
        play() {},
        setMasterGain() {},
        setTrackGain() {},
        isUnlocked: () => false,
        async unlock() {
          customAttempts += 1
          return false
        },
      },
      autoSuspendOnHidden: false,
      gestureUnlock: {
        pointerTriggers: { mouse: 'up', touch: 'down', pen: 'both' },
        requireTrusted: true,
      },
    })
    const customTarget = createGestureTarget()
    customAudio.bindGestureUnlock(customTarget)

    expect(customTarget.hasType('touchstart')).toBe(true)
    expect(customTarget.hasType('touchend')).toBe(false)

    // 不可信事件被拦截。
    customTarget.dispatch('pointerup', { type: 'pointerup', pointerType: 'mouse', isTrusted: false })
    customTarget.dispatch('touchstart', { type: 'touchstart' })
    expect(customAttempts).toBe(0)

    // 鼠标按下跳过、抬起触发。
    customTarget.dispatch('pointerdown', { type: 'pointerdown', pointerType: 'mouse', isTrusted: true })
    expect(customAttempts).toBe(0)
    customTarget.dispatch('pointerup', { type: 'pointerup', pointerType: 'mouse', isTrusted: true })
    await flushMicrotasks()
    expect(customAttempts).toBe(1)

    // 触摸按下触发，伴生 pointerdown(touch) 去重。
    customTarget.dispatch('touchstart', { type: 'touchstart', isTrusted: true })
    customTarget.dispatch('pointerdown', { type: 'pointerdown', pointerType: 'touch', isTrusted: true })
    await flushMicrotasks()
    expect(customAttempts).toBe(2)

    // 笔按下和抬起均触发。
    customTarget.dispatch('pointerdown', { type: 'pointerdown', pointerType: 'pen', isTrusted: true })
    await flushMicrotasks()
    customTarget.dispatch('pointerup', { type: 'pointerup', pointerType: 'pen', isTrusted: true })
    await flushMicrotasks()
    expect(customAttempts).toBe(4)

    customAudio.dispose()
  })

  it('重启解锁与旧尝试晚到不影响静音状态，dispose 后旧尝试晚到不得改状态或重挂监听', async () => {
    const first = createDeferred<boolean>()
    const second = createDeferred<boolean>()
    let attempts = 0

    const audio = createAudioController({
      backend: {
        play() {},
        setMasterGain() {},
        setTrackGain() {},
        isUnlocked: () => false,
        unlock() {
          attempts += 1
          return attempts === 1 ? first.promise : second.promise
        },
      },
      autoSuspendOnHidden: false,
      initialMasterVolume: 0.6,
      initialTracks: { bgm: { volume: 0.5, muted: true }, sfx: { volume: 0.4 } },
    })
    audio.setHostMuted(true)
    audio.setMasterMuted(true)

    const target = createGestureTarget()
    audio.bindGestureUnlock(target)

    target.dispatch('touchend', { type: 'touchend' })
    target.dispatch('touchend', { type: 'touchend' })
    second.resolve(true)
    await flushMicrotasks()
    first.reject(new Error('late error'))
    await flushMicrotasks()

    expect(audio.state.unlockState).toBe('unlocked')
    expect(audio.state.hostMuted).toBe(true)
    expect(audio.state.masterMuted).toBe(true)
    expect(audio.state.masterVolume).toBeCloseTo(0.6, 5)
    expect(audio.state.tracks.bgm.muted).toBe(true)
    expect(audio.state.tracks.sfx.volume).toBeCloseTo(0.4, 5)
    expect(audio.getEffectiveGain('bgm')).toBe(0)
    expect(audio.getEffectiveGain('sfx')).toBe(0)
    audio.dispose()

    // dispose 后旧尝试晚到（resolve(true) / resolve(false) / reject）均不得改状态或重挂监听。
    for (const outcome of ['resolve-true', 'resolve-false', 'reject'] as const) {
      const pending = createDeferred<boolean>()
      const ctrl = createAudioController({
        backend: {
          play() {},
          setMasterGain() {},
          setTrackGain() {},
          isUnlocked: () => false,
          unlock: () => pending.promise,
        },
        autoSuspendOnHidden: false,
      })
      const t = createGestureTarget()
      ctrl.bindGestureUnlock(t)

      t.dispatch('touchend', { type: 'touchend' })
      expect(ctrl.state.unlockState).toBe('unlocking')
      const addBeforeDispose = t.addCalls

      ctrl.dispose()
      expect(t.activeCount()).toBe(0)
      expect(t.addCalls).toBe(t.removeCalls)

      if (outcome === 'resolve-true') pending.resolve(true)
      else if (outcome === 'resolve-false') pending.resolve(false)
      else pending.reject(new Error('late after dispose'))
      await flushMicrotasks()

      expect(ctrl.state.unlockState).toBe('unlocking')
      expect(t.activeCount()).toBe(0)
      expect(t.addCalls).toBe(addBeforeDispose)
      expect(t.addCalls).toBe(t.removeCalls)
    }
  })
})
