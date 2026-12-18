import assert from 'node:assert/strict'
import { describe, test } from 'vite-plus/test'
import { createWatchFilter, mergeTaskKind, SerialLatestQueue, type TaskKind } from '../src/backend.ts'
import { buildCargoArgv, parseCargoBuildMessage, selectBinExecutable } from '../src/build.ts'
import { QUEUE_DEBOUNCE_MS, SHORT_WAIT_MS } from './limits.ts'

describe('serial latest queue, watch filter, and cargo message parser', () => {
  test('SerialLatestQueue merges pending tasks and aborts stale in-flight build', async () => {
    const started: TaskKind[] = []
    let abortedCount = 0
    let releaseFirst!: () => void

    const queue = new SerialLatestQueue(async (kind, signal) => {
      started.push(kind)
      if (started.length === 1) {
        await new Promise<void>((resolve) => {
          signal.addEventListener('abort', () => {
            abortedCount += 1
            resolve()
          })
          releaseFirst = resolve
        })
      }
    }, QUEUE_DEBOUNCE_MS)

    queue.enqueue('build-and-restart')
    await Promise.resolve()
    // 运行期间连续提交 restart-only 与 build-and-restart，应合并为一次 build-and-restart。
    queue.enqueue('restart-only')
    queue.enqueue('build-and-restart')
    queue.enqueue('restart-only')

    await new Promise((resolve) => setTimeout(resolve, SHORT_WAIT_MS))
    releaseFirst?.()
    queue.close()

    assert.equal(abortedCount, 1)
    assert.deepEqual(started, ['build-and-restart', 'build-and-restart'])
  })

  test('mergeTaskKind upgrades restart-only when paired with build-and-restart', () => {
    assert.equal(mergeTaskKind(null, 'restart-only'), 'restart-only')
    assert.equal(mergeTaskKind('restart-only', 'restart-only'), 'restart-only')
    assert.equal(mergeTaskKind('restart-only', 'build-and-restart'), 'build-and-restart')
    assert.equal(mergeTaskKind('build-and-restart', 'restart-only'), 'build-and-restart')
  })

  test('createWatchFilter classifies rust/config files and excludes target, node_modules, and generated output', () => {
    const filter = createWatchFilter({
      cwd: '/repo',
      watch: ['src', 'Cargo.toml', 'Cargo.lock', 'build.rs'],
      watchConfig: ['config', '.env'],
      outPath: '/repo/web/src/kxed-rpc.ts',
    })

    assert.equal(filter('/repo/src/main.rs'), 'build-and-restart')
    assert.equal(filter('/repo/Cargo.toml'), 'build-and-restart')
    assert.equal(filter('/repo/Cargo.lock'), 'build-and-restart')
    assert.equal(filter('/repo/build.rs'), 'build-and-restart')
    assert.equal(filter('/repo/config/default.toml'), 'restart-only')
    assert.equal(filter('/repo/.env'), 'restart-only')
    assert.equal(filter('/repo/.env.local'), 'restart-only')

    assert.equal(filter('/repo/target/debug/app'), null)
    assert.equal(filter('/repo/target/src/gen.rs'), null)
    assert.equal(filter('/repo/web/node_modules/pkg/src/a.rs'), null)
    assert.equal(filter('/repo/web/src/kxed-rpc.ts'), null)
    assert.equal(filter('/repo/web/src/kxed-rpc.ts.tmp-1234'), null)
    assert.equal(filter('/repo/src/notes.md'), null)
  })

  test('createWatchFilter does not ignore a project that lives under a directory named target', () => {
    const filter = createWatchFilter({
      cwd: '/work/target/app',
      watch: ['src'],
      watchConfig: [],
      outPath: '/work/target/app/web/kxed-rpc.ts',
    })
    assert.equal(filter('/work/target/app/src/main.rs'), 'build-and-restart')
    assert.equal(filter('/work/target/app/target/debug/app'), null)
  })

  test('cargo build json parser and bin selector handle single and multi-bin workspaces', () => {
    const artifact = parseCargoBuildMessage(
      JSON.stringify({
        reason: 'compiler-artifact',
        package_id: 'path+file:///repo#app@0.1.0',
        target: { name: 'app', kind: ['bin'] },
        executable: '/repo/target/debug/app',
      }),
    )
    assert.deepEqual(artifact, {
      kind: 'artifact',
      artifact: {
        executable: '/repo/target/debug/app',
        targetName: 'app',
        packageId: 'path+file:///repo#app@0.1.0',
      },
    })

    const diag = parseCargoBuildMessage(
      JSON.stringify({
        reason: 'compiler-message',
        message: { level: 'error', rendered: 'error[E0425]: cannot find value' },
      }),
    )
    assert.deepEqual(diag, {
      kind: 'diagnostic',
      level: 'error',
      rendered: 'error[E0425]: cannot find value',
    })

    const bins = [
      { executable: '/repo/target/debug/api', targetName: 'api', packageId: 'path+file:///repo#api@0.1.0' },
      { executable: '/repo/target/debug/worker', targetName: 'worker', packageId: 'path+file:///repo#worker@0.1.0' },
    ]
    assert.equal(selectBinExecutable([bins[0]]), '/repo/target/debug/api')
    assert.equal(selectBinExecutable(bins, 'worker'), '/repo/target/debug/worker')
    assert.throws(() => selectBinExecutable(bins), /backend\.package/)
    assert.throws(() => selectBinExecutable([]), /未产出任何 bin/)

    assert.deepEqual(buildCargoArgv(['cargo', 'build'], 'api'), ['cargo', 'build', '--message-format=json-render-diagnostics', '-p', 'api'])
  })
})
