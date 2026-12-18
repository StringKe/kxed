import { describe, expect, it, vi } from 'vitest'
import { createEffect, createRoot } from 'solid-js'
import { createPlatformAdapter, type VisibilityListener } from '@kxed/solid'
import {
  createAudioController,
  type AudioBackendAdapter,
  type AudioPlayRequest,
  type AudioUnlockState,
  type GestureUnlockTarget,
} from '../src/index.js'

const GESTURE_EVENT_COUNT = 5

interface MockGestureTarget extends GestureUnlockTarget {
  addCalls: number
  removeCalls: number
  activeCount(): number
  listenerCount(type: string): number
  dispatch(type: string): void
}

function createMockGestureTarget(): MockGestureTarget {
  const listeners = new Map<string, Set<() => void>>()
  let addCalls = 0
  let removeCalls = 0
  return {
    get addCalls() {
      return addCalls
    },
    get removeCalls() {
      return removeCalls
    },
    addEventListener(type, fn) {
      addCalls += 1
      let set = listeners.get(type)
      if (!set) {
        set = new Set()
        listeners.set(type, set)
      }
      set.add(fn)
    },
    removeEventListener(type, fn) {
      removeCalls += 1
      listeners.get(type)?.delete(fn)
    },
    activeCount() {
      let total = 0
      for (const set of listeners.values()) total += set.size
      return total
    },
    listenerCount(type) {
      return listeners.get(type)?.size ?? 0
    },
    dispatch(type) {
      for (const fn of Array.from(listeners.get(type) ?? [])) {
        fn()
      }
    },
  }
}

function createMockVisibility(initialHidden = false) {
  let hidden = initialHidden
  const listeners = new Set<VisibilityListener>()
  const platform = createPlatformAdapter({
    visibility: {
      isHidden: () => hidden,
      subscribe(fn) {
        listeners.add(fn)
        return () => listeners.delete(fn)
      },
    },
  })
  return {
    platform,
    listeners,
    setHidden(next: boolean) {
      hidden = next
      for (const fn of Array.from(listeners)) fn(next)
    },
  }
}

async function flushMicrotasks(rounds = 4): Promise<void> {
  for (let i = 0; i < rounds; i += 1) {
    await Promise.resolve()
  }
}

describe('AudioController', () => {
  it('管理 bgm/sfx/voice 三轨增益、首次手势解锁及 @kxed/solid 切后台静音恢复（兼容旧后端协议）', async () => {
    const vis = createMockVisibility(false)
    const calls: Array<{ id: string; req: AudioPlayRequest }> = []
    let suspended = 0
    let resumed = 0
    let unlockCalls = 0
    const trackGains: Partial<Record<string, number>> = {}

    const backend: AudioBackendAdapter = {
      async unlock() {
        unlockCalls += 1
        return true
      },
      play(id, req) {
        calls.push({ id, req })
        return `${id}-handle`
      },
      setMasterGain() {},
      setTrackGain(track, gain) {
        trackGains[track] = gain
      },
      suspend() {
        suspended += 1
      },
      resume() {
        resumed += 1
      },
    }

    const audio = createAudioController({
      backend,
      platform: vis.platform,
      initialMasterVolume: 0.8,
      initialTracks: {
        bgm: { volume: 0.5 },
        sfx: { volume: 1 },
      },
    })

    const target = createMockGestureTarget()
    audio.bindGestureUnlock(target)

    target.dispatch('pointerdown')
    await flushMicrotasks()
    expect(unlockCalls).toBe(1)
    expect(audio.state.unlockState).toBe('unlocked')
    expect(target.activeCount()).toBe(0)

    audio.play('theme', { track: 'bgm' })
    // 请求只带调用方音量，增益（主音量 0.8 × bgm 0.5）经 setTrackGain 推给后端
    expect(calls[0]?.req.volume).toBe(1)
    expect(trackGains.bgm).toBeCloseTo(0.4, 5)
    expect(calls[0]?.req.loop).toBe(true)

    audio.play('hit', { track: 'sfx', volume: 0.3 })
    expect(calls[1]?.req.volume).toBeCloseTo(0.3, 5)

    vis.setHidden(true)
    expect(suspended).toBe(1)
    expect(audio.getEffectiveGain('sfx')).toBe(0)

    vis.setHidden(false)
    expect(resumed).toBe(1)
    expect(audio.getEffectiveGain('sfx')).toBeCloseTo(0.8, 5)
    expect(audio.state.unlockState).toBe('unlocked')
    expect(target.activeCount()).toBe(0)

    const unlockSpy = vi.spyOn(backend, 'unlock')
    expect(await audio.unlock()).toBe(true)
    expect(unlockSpy).not.toHaveBeenCalled()

    audio.dispose()
    vis.platform.dispose()
  })

  it('iOS 切后台回前台 resume 返回 false 或 reject 时回到 locked 并等下一次手势重新解锁', async () => {
    const vis = createMockVisibility(false)
    let unlockCalls = 0
    let resumeMode: 'false' | 'reject' | 'void_locked' | 'ok' = 'false'
    let ctxRunning = false

    const backend: AudioBackendAdapter = {
      async unlock() {
        unlockCalls += 1
        ctxRunning = true
        return true
      },
      play() {},
      setMasterGain() {},
      setTrackGain() {},
      suspend() {
        ctxRunning = false
      },
      async resume() {
        if (resumeMode === 'false') return false
        if (resumeMode === 'reject') throw new Error('NotAllowedError')
        if (resumeMode === 'void_locked') {
          ctxRunning = false
          return
        }
        ctxRunning = true
        return true
      },
      isUnlocked: () => ctxRunning,
    }

    const audio = createAudioController({ backend, platform: vis.platform })
    const target = createMockGestureTarget()
    audio.bindGestureUnlock(target)

    target.dispatch('touchend')
    await flushMicrotasks()
    expect(unlockCalls).toBe(1)
    expect(audio.state.unlockState).toBe('unlocked')
    expect(target.activeCount()).toBe(0)

    for (const mode of ['false', 'reject', 'void_locked'] as const) {
      resumeMode = mode
      vis.setHidden(true)
      vis.setHidden(false)
      await flushMicrotasks()

      expect(audio.state.unlockState).toBe('locked')
      expect(target.activeCount()).toBe(GESTURE_EVENT_COUNT)

      target.dispatch('pointerdown')
      await flushMicrotasks()
      expect(audio.state.unlockState).toBe('unlocked')
      expect(target.activeCount()).toBe(0)
    }

    expect(unlockCalls).toBe(4)

    resumeMode = 'ok'
    vis.setHidden(true)
    vis.setHidden(false)
    await flushMicrotasks()
    expect(audio.state.unlockState).toBe('unlocked')
    expect(target.activeCount()).toBe(0)
    expect(unlockCalls).toBe(4)

    audio.dispose()
    vis.platform.dispose()
  })

  it('后端中断回调与 notifyInterrupted 触发后回到 locked 并通过下一次手势重新解锁', async () => {
    const interruption = { trigger: null as (() => void) | null }
    let unsubscribed = 0
    let resumeCalls = 0

    const backend: AudioBackendAdapter = {
      play() {},
      setMasterGain() {},
      setTrackGain() {},
      async resume() {
        resumeCalls += 1
        return true
      },
      subscribeInterruption(onInterrupted) {
        interruption.trigger = onInterrupted
        return () => {
          unsubscribed += 1
          interruption.trigger = null
        }
      },
    }

    const audio = createAudioController({ backend, autoSuspendOnHidden: false })
    const target = createMockGestureTarget()
    audio.bindGestureUnlock(target)

    target.dispatch('click')
    await flushMicrotasks()
    expect(resumeCalls).toBe(1)
    expect(audio.state.unlockState).toBe('unlocked')
    expect(target.activeCount()).toBe(0)

    interruption.trigger?.()
    expect(audio.state.unlockState).toBe('locked')
    expect(target.activeCount()).toBe(GESTURE_EVENT_COUNT)

    target.dispatch('touchend')
    await flushMicrotasks()
    expect(resumeCalls).toBe(2)
    expect(audio.state.unlockState).toBe('unlocked')
    expect(target.activeCount()).toBe(0)

    audio.notifyInterrupted()
    expect(audio.state.unlockState).toBe('locked')
    expect(target.activeCount()).toBe(GESTURE_EVENT_COUNT)

    target.dispatch('keydown')
    await flushMicrotasks()
    expect(resumeCalls).toBe(3)
    expect(audio.state.unlockState).toBe('unlocked')

    audio.dispose()
    expect(unsubscribed).toBe(1)
    expect(target.addCalls).toBe(target.removeCalls)
  })

  it('同一目标多次绑定只挂一份监听，且按绑定句柄计数释放', async () => {
    let unlockCalls = 0
    const backend: AudioBackendAdapter = {
      async unlock() {
        unlockCalls += 1
        return true
      },
      play() {},
      setMasterGain() {},
      setTrackGain() {},
    }

    const audio = createAudioController({ backend, autoSuspendOnHidden: false })
    const target = createMockGestureTarget()

    const unbind1 = audio.bindGestureUnlock(target)
    const unbind2 = audio.bindGestureUnlock(target)

    expect(target.addCalls).toBe(GESTURE_EVENT_COUNT)
    expect(target.listenerCount('pointerdown')).toBe(1)

    unbind1()
    unbind1()
    expect(target.removeCalls).toBe(0)
    expect(target.activeCount()).toBe(GESTURE_EVENT_COUNT)

    target.dispatch('pointerdown')
    await flushMicrotasks()
    expect(unlockCalls).toBe(1)
    expect(audio.state.unlockState).toBe('unlocked')
    expect(target.activeCount()).toBe(0)

    const lateTarget = createMockGestureTarget()
    const unbindLate = audio.bindGestureUnlock(lateTarget)
    expect(lateTarget.addCalls).toBe(0)

    audio.notifyInterrupted()
    expect(target.activeCount()).toBe(GESTURE_EVENT_COUNT)
    expect(lateTarget.activeCount()).toBe(GESTURE_EVENT_COUNT)

    unbind2()
    expect(target.activeCount()).toBe(0)
    expect(target.addCalls).toBe(target.removeCalls)

    unbindLate()
    expect(lateTarget.activeCount()).toBe(0)
    expect(lateTarget.addCalls).toBe(lateTarget.removeCalls)

    audio.dispose()
  })

  it('dispose 自动释放全部托管监听与订阅，且之后不再触发任何监听绑定或 backend.unlock 调用', async () => {
    let hidden = false
    const directVisibilityListeners = new Set<VisibilityListener>()
    const visibility = {
      isHidden: () => hidden,
      subscribe(fn: VisibilityListener) {
        directVisibilityListeners.add(fn)
        return () => directVisibilityListeners.delete(fn)
      },
    }
    let unsubInterruptionCalls = 0
    let unlockCalls = 0
    let resumeCalls = 0
    let suspendCalls = 0
    const interruption = { trigger: null as (() => void) | null }

    const backend: AudioBackendAdapter = {
      async unlock() {
        unlockCalls += 1
        return true
      },
      suspend() {
        suspendCalls += 1
      },
      async resume() {
        resumeCalls += 1
        return true
      },
      play() {},
      setMasterGain() {},
      setTrackGain() {},
      subscribeInterruption(cb) {
        interruption.trigger = cb
        return () => {
          unsubInterruptionCalls += 1
        }
      },
    }

    const audio = createAudioController({ backend, visibility })
    const targetA = createMockGestureTarget()
    const targetB = createMockGestureTarget()

    audio.bindGestureUnlock(targetA)
    audio.bindGestureUnlock(targetA)
    audio.bindGestureUnlock(targetB)

    expect(targetA.activeCount()).toBe(GESTURE_EVENT_COUNT)
    expect(targetB.activeCount()).toBe(GESTURE_EVENT_COUNT)
    expect(directVisibilityListeners.size).toBe(1)

    audio.dispose()
    audio.dispose()

    expect(targetA.activeCount()).toBe(0)
    expect(targetB.activeCount()).toBe(0)
    expect(targetA.addCalls).toBe(targetA.removeCalls)
    expect(targetB.addCalls).toBe(targetB.removeCalls)
    expect(unsubInterruptionCalls).toBe(1)
    expect(directVisibilityListeners.size).toBe(0)

    const targetC = createMockGestureTarget()
    audio.bindGestureUnlock(targetC)
    expect(targetC.addCalls).toBe(0)

    interruption.trigger?.()
    audio.notifyInterrupted()
    hidden = true
    audio.handleVisibilityChange(true)
    hidden = false
    audio.handleVisibilityChange(false)
    expect(await audio.unlock()).toBe(false)
    targetA.dispatch('pointerdown')
    await flushMicrotasks()

    expect(unlockCalls).toBe(0)
    expect(suspendCalls).toBe(0)
    expect(resumeCalls).toBe(0)
    expect(targetA.activeCount()).toBe(0)
    expect(targetB.activeCount()).toBe(0)
  })

  it('防止异步 resume 竞态写脏状态，同步抛错不锁死后续解锁，并保留 Solid 响应式更新', async () => {
    const vis = createMockVisibility(false)
    let shouldThrowSync = true
    const staleResume = { resolve: null as ((value: boolean) => void) | null }
    let unlockCalls = 0

    const backend: AudioBackendAdapter = {
      unlock() {
        unlockCalls += 1
        if (shouldThrowSync) {
          shouldThrowSync = false
          throw new Error('sync failure')
        }
        return Promise.resolve(true)
      },
      play() {},
      setMasterGain() {},
      setTrackGain() {},
      resume() {
        return new Promise<boolean>((resolve) => {
          staleResume.resolve = resolve
        })
      },
    }

    const audio = createAudioController({ backend, platform: vis.platform })
    const seen: AudioUnlockState[] = []
    const disposeEffect = createRoot((dispose) => {
      createEffect(
        () => audio.state.unlockState,
        (state) => {
          seen.push(state)
        },
      )
      return dispose
    })

    expect(await audio.unlock()).toBe(false)
    expect(audio.state.unlockState).toBe('locked')

    expect(await audio.unlock()).toBe(true)
    expect(audio.state.unlockState).toBe('unlocked')
    expect(unlockCalls).toBe(2)

    vis.setHidden(true)
    vis.setHidden(false)
    expect(staleResume.resolve).not.toBeNull()

    vis.setHidden(true)
    staleResume.resolve?.(false)
    await flushMicrotasks()
    expect(audio.state.unlockState).toBe('unlocked')

    audio.notifyInterrupted()
    expect(audio.state.unlockState).toBe('locked')
    expect(seen).toContain('unlocked')
    expect(seen.at(-1)).toBe('locked')

    disposeEffect()
    audio.dispose()
    vis.platform.dispose()
  })
})
