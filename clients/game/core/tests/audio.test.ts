import { describe, expect, it, vi } from 'vitest'
import { createEffect, createRoot } from 'solid-js'
import {
  createAudioController,
  type AudioBackendAdapter,
  type AudioPlayRequest,
  type AudioUnlockState,
} from '../src/index.js'
import { createGestureTarget, flushMicrotasks, GESTURE_EVENT_COUNT, permutations } from './audio_fixture.js'
import { createMockVisibility, createVisibilitySource } from './visibility.js'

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

    const target = createGestureTarget()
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

  it('前台恢复成功则维持解锁，失败则重挂监听并等待下一次手势', async () => {
    const modes = ['false', 'reject', 'void_locked', 'ok'] as const
    for (const sequence of permutations(modes)) {
      const vis = createMockVisibility()
      let unlockCalls = 0
      let running = false
      const backend: AudioBackendAdapter = {
        play() {},
        setMasterGain() {},
        setTrackGain() {},
        async unlock() {
          unlockCalls++
          running = true
          return true
        },
        suspend() { running = false },
        isUnlocked: () => running,
      }
      const audio = createAudioController({ backend, platform: vis.platform })
      const target = createGestureTarget()
      audio.bindGestureUnlock(target)
      target.dispatch('touchend')
      await flushMicrotasks()
      let expected = 1
      expect(unlockCalls).toBe(expected)
      expect(audio.state.unlockState).toBe('unlocked')
      expect(target.activeCount()).toBe(0)

      for (const mode of sequence) {
        backend.resume = async () => {
          if (mode === 'false') return false
          if (mode === 'reject') throw new Error('NotAllowedError')
          if (mode === 'void_locked') return
          running = true
          return true
        }
        vis.setHidden(true)
        vis.setHidden(false)
        await flushMicrotasks()
        if (mode !== 'ok') {
          expect(audio.state.unlockState).toBe('locked')
          expect(target.activeCount()).toBe(GESTURE_EVENT_COUNT)
          target.dispatch('pointerdown')
          expected++
          await flushMicrotasks()
        }
        expect(audio.state.unlockState).toBe('unlocked')
        expect(target.activeCount()).toBe(0)
        expect(unlockCalls).toBe(expected)
      }
      expect(unlockCalls).toBe(4)
      audio.dispose()
      expect(target.addCalls).toBe(target.removeCalls)
      vis.platform.dispose()
    }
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
    const target = createGestureTarget()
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
    const target = createGestureTarget()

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

    const lateTarget = createGestureTarget()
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

  it('dispose 自动释放全部托管监听与订阅，迟到事件不能唤醒音频', async () => {
    for (let count = 1; count <= 6; count++) {
      const { visibility, listeners, setHidden } = createVisibilitySource()
      const unsubscribe = vi.fn()
      let interrupt!: () => void
      const backend = {
        unlock: vi.fn(async () => true),
        suspend: vi.fn(),
        resume: vi.fn(async () => true),
        play() {},
        setMasterGain() {},
        setTrackGain() {},
        subscribeInterruption(cb: () => void) {
          interrupt = cb
          return unsubscribe
        },
      }
      const audio = createAudioController({ backend, visibility })
      const targets = Array.from({ length: count }, () => createGestureTarget())
      for (const [i, target] of targets.entries()) {
        for (let j = i; j < count; j++) audio.bindGestureUnlock(target)
        expect(target.activeCount()).toBe(GESTURE_EVENT_COUNT)
      }
      expect(listeners.size).toBe(1)
      audio.dispose()
      audio.dispose()
      for (const target of targets) {
        expect(target.activeCount()).toBe(0)
        expect(target.addCalls).toBe(target.removeCalls)
      }
      expect(unsubscribe).toHaveBeenCalledTimes(1)
      expect(listeners.size).toBe(0)

      const late = createGestureTarget()
      audio.bindGestureUnlock(late)
      expect(late.addCalls).toBe(0)
      interrupt()
      audio.notifyInterrupted()
      for (const hidden of [true, false]) {
        setHidden(hidden)
        audio.handleVisibilityChange(hidden)
      }
      expect(await audio.unlock()).toBe(false)
      for (const target of targets) target.dispatch('pointerdown')
      await flushMicrotasks()
      expect(backend.unlock).not.toHaveBeenCalled()
      expect(backend.suspend).not.toHaveBeenCalled()
      expect(backend.resume).not.toHaveBeenCalled()
      for (const target of targets) expect(target.activeCount()).toBe(0)
    }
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
