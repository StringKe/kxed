import { describe, expect, it } from 'vitest'
import { createAudioController, type AudioBackendAdapter } from '../src/index.js'

describe('AudioController 被取代的解锁尝试', () => {
  it('后端 Promise 永不返回时，被新手势取代的 unlock() 调用仍然结束并返回 false', async () => {
    let attempts = 0
    let resolveSecond!: (value: boolean) => void
    const backend: AudioBackendAdapter = {
      play() {},
      setMasterGain() {},
      setTrackGain() {},
      isUnlocked: () => false,
      unlock() {
        attempts += 1
        return attempts === 1
          ? new Promise<boolean>(() => {})
          : new Promise<boolean>((resolve) => {
              resolveSecond = resolve
            })
      },
    }

    const audio = createAudioController({ backend, autoSuspendOnHidden: false })
    const superseded = audio.unlock({ restartIfPending: true, gesture: 'tap-1' })
    const restarted = audio.unlock({ restartIfPending: true, gesture: 'tap-2' })
    expect(attempts).toBe(2)
    await expect(superseded).resolves.toBe(false)

    resolveSecond(true)
    await expect(restarted).resolves.toBe(true)

    audio.dispose()
  })

  it('后端 Promise 永不返回时，dispose 后 unlock() 调用仍然结束并返回 false', async () => {
    const backend: AudioBackendAdapter = {
      play() {},
      setMasterGain() {},
      setTrackGain() {},
      isUnlocked: () => false,
      unlock: () => new Promise<boolean>(() => {}),
    }

    const audio = createAudioController({ backend, autoSuspendOnHidden: false })
    const pending = audio.unlock()
    audio.dispose()
    await expect(pending).resolves.toBe(false)
  })
})
