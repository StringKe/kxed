import { describe, expect, it, vi } from 'vitest'
import { createPlatformAdapter, type VisibilityListener } from '@kxed/solid'
import { createAudioController, type AudioBackendAdapter, type AudioPlayRequest } from '../src/index.js'

describe('AudioController', () => {
  it('管理 bgm/sfx/voice 三轨增益、首次手势解锁及 @kxed/solid 切后台静音恢复', async () => {
    let hidden = false
    const visibilityListeners = new Set<VisibilityListener>()
    const platform = createPlatformAdapter({
      visibility: {
        isHidden: () => hidden,
        subscribe(fn) {
          visibilityListeners.add(fn)
          return () => visibilityListeners.delete(fn)
        },
      },
    })

    const calls: Array<{ id: string; req: AudioPlayRequest }> = []
    let suspended = 0
    let resumed = 0
    let unlockCalls = 0

    const backend: AudioBackendAdapter = {
      async unlock() {
        unlockCalls += 1
        return true
      },
      play(id, req) {
        calls.push({ id, req })
        return `${id}-handle`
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
      platform,
      initialMasterVolume: 0.8,
      initialTracks: {
        bgm: { volume: 0.5 },
        sfx: { volume: 1 },
      },
    })

    const gestureListeners = new Map<string, Set<() => void>>()
    const unbind = audio.bindGestureUnlock({
      addEventListener(type, fn) {
        let s = gestureListeners.get(type)
        if (!s) {
          s = new Set()
          gestureListeners.set(type, s)
        }
        s.add(fn)
      },
      removeEventListener(type, fn) {
        gestureListeners.get(type)?.delete(fn)
      },
    })

    for (const fn of gestureListeners.get('pointerdown') ?? []) fn()
    await Promise.resolve()
    await Promise.resolve()
    expect(unlockCalls).toBe(1)
    expect(audio.state.unlockState).toBe('unlocked')
    unbind()

    audio.play('theme', { track: 'bgm' })
    expect(calls[0]?.req.volume).toBeCloseTo(0.4, 5)
    expect(calls[0]?.req.loop).toBe(true)

    hidden = true
    for (const fn of visibilityListeners) fn(true)
    expect(suspended).toBe(1)
    expect(audio.getEffectiveGain('sfx')).toBe(0)

    hidden = false
    for (const fn of visibilityListeners) fn(false)
    expect(resumed).toBe(1)
    expect(audio.getEffectiveGain('sfx')).toBeCloseTo(0.8, 5)

    const stopSpy = vi.spyOn(backend, 'unlock')
    await audio.unlock()
    expect(stopSpy).not.toHaveBeenCalled()

    audio.dispose()
    platform.dispose()
  })
})
