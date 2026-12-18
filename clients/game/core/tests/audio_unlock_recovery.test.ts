import { describe, expect, it } from 'vitest'
import {
  createAudioController,
  DEFAULT_POINTER_TRIGGERS,
  type AudioBackendAdapter,
  type GestureListenerOptions,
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

interface RichMockTarget extends GestureUnlockTarget {
  addCalls: number
  removeCalls: number
  lastAddOptions?: GestureListenerOptions
  lastRemoveOptions?: boolean | { capture?: boolean }
  activeCount(): number
  hasType(type: string): boolean
  dispatch(type: string, event?: GestureUnlockEvent): void
}

function createRichMockTarget(): RichMockTarget {
  const listeners = new Map<string, Set<(event?: GestureUnlockEvent) => void>>()
  let addCalls = 0
  let removeCalls = 0
  let lastAddOptions: GestureListenerOptions | undefined
  let lastRemoveOptions: boolean | { capture?: boolean } | undefined

  return {
    get addCalls() {
      return addCalls
    },
    get removeCalls() {
      return removeCalls
    },
    get lastAddOptions() {
      return lastAddOptions
    },
    get lastRemoveOptions() {
      return lastRemoveOptions
    },
    addEventListener(type, fn, opts) {
      addCalls += 1
      lastAddOptions = opts
      let set = listeners.get(type)
      if (!set) {
        set = new Set()
        listeners.set(type, set)
      }
      set.add(fn)
    },
    removeEventListener(type, fn, opts) {
      removeCalls += 1
      lastRemoveOptions = opts
      listeners.get(type)?.delete(fn)
    },
    activeCount() {
      let total = 0
      for (const set of listeners.values()) total += set.size
      return total
    },
    hasType(type) {
      return (listeners.get(type)?.size ?? 0) > 0
    },
    dispatch(type, event) {
      for (const fn of Array.from(listeners.get(type) ?? [])) {
        fn(event)
      }
    },
  }
}

describe('AudioController 解锁悬挂重启、同手势去重与指针触发配置', () => {
  it('首个 resume 悬挂时，新手势放弃旧尝试并重新发起，旧尝试晚到失败不得回退已解锁状态', async () => {
    const first = createDeferred<boolean>()
    const second = createDeferred<boolean>()
    let running = false
    let attempts = 0

    const backend: AudioBackendAdapter = {
      play() {},
      setMasterGain() {},
      setTrackGain() {},
      isUnlocked: () => running,
      unlock() {
        attempts += 1
        return attempts === 1 ? first.promise : second.promise
      },
    }

    const audio = createAudioController({ backend, autoSuspendOnHidden: false })
    const target = createRichMockTarget()
    audio.bindGestureUnlock(target)

    target.dispatch('touchend', { type: 'touchend', isTrusted: true })
    await flushMicrotasks()
    expect(attempts).toBe(1)
    expect(audio.state.unlockState).toBe('unlocking')
    expect(target.activeCount()).toBe(5)

    // 后端尚未 running，第二次独立触摸抬起应放弃挂起的旧尝试并重新发起。
    target.dispatch('touchend', { type: 'touchend', isTrusted: true })
    expect(attempts).toBe(2)
    expect(audio.state.unlockState).toBe('unlocking')

    running = true
    second.resolve(true)
    await flushMicrotasks()
    expect(audio.state.unlockState).toBe('unlocked')
    expect(target.activeCount()).toBe(0)

    // 旧尝试晚到拒绝不得覆盖已解锁状态或重挂监听。
    first.reject(new Error('late refusal'))
    await flushMicrotasks()
    expect(audio.state.unlockState).toBe('unlocked')
    expect(target.activeCount()).toBe(0)

    audio.dispose()
  })

  it('旧尝试晚到成功不得覆盖新尝试状态，且后端已 running 时新手势不重复重启', async () => {
    const first = createDeferred<boolean>()
    const second = createDeferred<boolean>()
    let running = false
    let attempts = 0

    const backend: AudioBackendAdapter = {
      play() {},
      setMasterGain() {},
      setTrackGain() {},
      isUnlocked: () => running,
      unlock() {
        attempts += 1
        return attempts === 1 ? first.promise : second.promise
      },
    }

    const audio = createAudioController({ backend, autoSuspendOnHidden: false })
    const target = createRichMockTarget()
    audio.bindGestureUnlock(target)

    target.dispatch('touchend', { type: 'touchend' })
    expect(attempts).toBe(1)

    // 新手势开启第 2 代尝试，随后第 1 代旧尝试晚到 resolve(true) 必须被代号过滤。
    target.dispatch('touchend', { type: 'touchend' })
    expect(attempts).toBe(2)

    first.resolve(true)
    await flushMicrotasks()
    expect(audio.state.unlockState).toBe('unlocking')
    expect(target.activeCount()).toBe(5)

    // 若此时后端已转为 running，再次新手势不应放弃正在收尾的尝试 2。
    running = true
    target.dispatch('touchend', { type: 'touchend' })
    expect(attempts).toBe(2)

    // 尝试 2 最终失败回退 locked 后，确认状态由当前代决定而非过期代。
    running = false
    second.resolve(false)
    await flushMicrotasks()
    expect(audio.state.unlockState).toBe('locked')
    expect(target.activeCount()).toBe(5)

    // 默认直接并发调用 unlock() 仍幂等复用，传 restartIfPending 才重启。
    const third = createDeferred<boolean>()
    const fourth = createDeferred<boolean>()
    let directCalls = 0
    const backend2: AudioBackendAdapter = {
      play() {},
      setMasterGain() {},
      setTrackGain() {},
      isUnlocked: () => false,
      unlock() {
        directCalls += 1
        return directCalls === 1 ? third.promise : fourth.promise
      },
    }
    const audio2 = createAudioController({ backend: backend2, autoSuspendOnHidden: false })
    const pA = audio2.unlock()
    const pB = audio2.unlock()
    expect(directCalls).toBe(1)
    const pC = audio2.unlock({ restartIfPending: true })
    expect(directCalls).toBe(2)
    third.resolve(true)
    fourth.resolve(false)
    expect(await pA).toBe(false)
    expect(await pB).toBe(false)
    expect(await pC).toBe(false)
    expect(audio2.state.unlockState).toBe('locked')

    audio.dispose()
    audio2.dispose()
  })

  it('同一次手势的伴生事件与跨目标冒泡去重，不误重启挂起尝试，独立新手势正常重启', async () => {
    let clockMs = 1_000
    let attempts = 0
    const pending: Array<Deferred<boolean>> = []

    const backend: AudioBackendAdapter = {
      play() {},
      setMasterGain() {},
      setTrackGain() {},
      isUnlocked: () => false,
      unlock() {
        attempts += 1
        const d = createDeferred<boolean>()
        pending.push(d)
        return d.promise
      },
    }

    const audio = createAudioController({
      backend,
      autoSuspendOnHidden: false,
      gestureUnlock: { now: () => clockMs },
    })
    const canvas = createRichMockTarget()
    const win = createRichMockTarget()
    audio.bindGestureUnlock(canvas)
    audio.bindGestureUnlock(win)

    // 1. 同一 Event 实例冒泡跨两个目标：只触发 1 次。
    const sharedTouchEnd: GestureUnlockEvent = { type: 'touchend', isTrusted: true }
    canvas.dispatch('touchend', sharedTouchEnd)
    win.dispatch('touchend', sharedTouchEnd)
    expect(attempts).toBe(1)

    // 2. 同一次触摸抬起的伴生 pointerup(touch) 与 click：均去重，不重启挂起中的尝试 1。
    clockMs += 5
    canvas.dispatch('pointerup', { type: 'pointerup', pointerType: 'touch', isTrusted: true })
    clockMs += 10
    canvas.dispatch('click', { type: 'click', isTrusted: true })
    expect(attempts).toBe(1)

    // 3. 第二次触摸（新的 pointerdown(touch) + pointerup(touch) + touchend + click）：重启 1 次并去重其余伴生事件。
    clockMs += 20
    canvas.dispatch('pointerdown', { type: 'pointerdown', pointerType: 'touch', isTrusted: true })
    expect(attempts).toBe(1)
    canvas.dispatch('pointerup', { type: 'pointerup', pointerType: 'touch', isTrusted: true })
    expect(attempts).toBe(2)
    canvas.dispatch('touchend', { type: 'touchend', isTrusted: true })
    canvas.dispatch('click', { type: 'click', isTrusted: true })
    expect(attempts).toBe(2)

    // 4. 鼠标长按超过 500ms 后松手产生的 click 仍视为同一次点击，不重复重启。
    clockMs += 20
    canvas.dispatch('pointerdown', { type: 'pointerdown', pointerType: 'mouse', isTrusted: true })
    expect(attempts).toBe(3)
    clockMs += 2_000
    canvas.dispatch('pointerup', { type: 'pointerup', pointerType: 'mouse', isTrusted: true })
    expect(attempts).toBe(3)
    clockMs += 5
    canvas.dispatch('click', { type: 'click', isTrusted: true })
    expect(attempts).toBe(3)

    // 5. 超过伴生窗口后的独立 click 正常触发新手势重启。
    clockMs += 600
    canvas.dispatch('click', { type: 'click', isTrusted: true })
    expect(attempts).toBe(4)

    pending.at(-1)?.resolve(true)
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
    const target = createRichMockTarget()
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
    const customTarget = createRichMockTarget()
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

    const target = createRichMockTarget()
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
      const t = createRichMockTarget()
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
