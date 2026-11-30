import { createEffect, createRoot } from 'solid-js'
import { describe, expect, it } from 'vitest'
import {
  createAudioController,
  type AudioBackendAdapter,
  type AudioPlayRequest,
  type AudioTrack,
  type VisibilityListener,
  type VisibilitySource,
} from '../src/index.js'

class StubVisibility implements VisibilitySource {
  private hidden = false
  private listeners = new Set<VisibilityListener>()

  isHidden(): boolean {
    return this.hidden
  }

  subscribe(listener: VisibilityListener): () => void {
    this.listeners.add(listener)
    return () => this.listeners.delete(listener)
  }

  setHidden(next: boolean): void {
    this.hidden = next
    for (const listener of this.listeners) {
      listener(next)
    }
  }
}

describe('AudioController', () => {
  it('computes reactive effective gains across bgm/sfx/voice tracks', () => {
    const played: Array<{ id: string; req: AudioPlayRequest }> = []
    const trackGains = new Map<AudioTrack, number>()
    const backend: AudioBackendAdapter = {
      play(id, req) {
        played.push({ id, req })
        return `handle:${id}`
      },
      setTrackGain(track, gain) {
        trackGains.set(track, gain)
      },
    }

    const audio = createAudioController({
      backend,
      autoSuspendOnHidden: false,
      initialMasterVolume: 0.8,
      initialTracks: { bgm: { volume: 0.5 } },
    })

    const observedBgm: number[] = []
    const stopEffect = createRoot((dispose) => {
      createEffect(() => {
        observedBgm.push(audio.state.tracks.bgm.volume)
      })
      return dispose
    })

    expect(audio.getEffectiveGain('bgm')).toBeCloseTo(0.4, 6)
    expect(trackGains.get('bgm')).toBeCloseTo(0.4, 6)

    audio.setTrackVolume('bgm', 0.25)
    expect(observedBgm).toEqual([0.5, 0.25])
    expect(audio.getEffectiveGain('bgm')).toBeCloseTo(0.2, 6)

    audio.setTrackMuted('sfx', true)
    expect(audio.getEffectiveGain('sfx')).toBe(0)

    const handle = audio.play('click', { track: 'voice', volume: 0.5 })
    expect(handle).toBe('handle:click')
    expect(played[0]?.req.volume).toBeCloseTo(0.4, 6)
    expect(played[0]?.req.track).toBe('voice')

    stopEffect()
    audio.dispose()
  })

  it('handles first user gesture unlock state machine', async () => {
    let shouldSucceed = false
    let calls = 0
    const audio = createAudioController({
      autoSuspendOnHidden: false,
      backend: {
        play: () => undefined,
        async unlock() {
          calls += 1
          return shouldSucceed
        },
      },
    })

    expect(audio.state.unlockState).toBe('locked')
    expect(await audio.unlock()).toBe(false)
    expect(audio.state.unlockState).toBe('locked')

    shouldSucceed = true
    const [first, second] = await Promise.all([audio.unlock(), audio.unlock()])
    expect(first).toBe(true)
    expect(second).toBe(true)
    expect(calls).toBe(2)
    expect(audio.state.unlockState).toBe('unlocked')
    audio.dispose()
  })

  it('mutes on background visibility and restores gains on foreground', () => {
    const visibility = new StubVisibility()
    let suspendCount = 0
    let resumeCount = 0
    const audio = createAudioController({
      visibility,
      backend: {
        play: () => undefined,
        suspend() {
          suspendCount += 1
        },
        resume() {
          resumeCount += 1
        },
      },
    })

    expect(audio.getEffectiveGain('bgm')).toBe(1)
    visibility.setHidden(true)
    expect(audio.state.suspendedByVisibility).toBe(true)
    expect(audio.getEffectiveGain('bgm')).toBe(0)
    expect(suspendCount).toBe(1)

    visibility.setHidden(false)
    expect(audio.state.suspendedByVisibility).toBe(false)
    expect(audio.getEffectiveGain('bgm')).toBe(1)
    expect(resumeCount).toBe(1)
    audio.dispose()
  })
})
