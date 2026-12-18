import { execFileSync } from 'node:child_process'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { runInThisContext } from 'node:vm'
import { expect, it } from 'vitest'
import { onCleanup } from 'solid-js'
import { hydrate, render } from '@solidjs/web'
import { ClientOnly } from '../src/index.js'

it('ClientOnly 服务端不创建子组件，客户端每次挂载只创建和清理一次', () => {
  const counts = [1, 2, 5, 8]
  const server = join(dirname(fileURLToPath(import.meta.url)), 'client_only_server.mjs')
  const result = execFileSync(process.execPath, [server, ...counts.map(String)], { encoding: 'utf8' })
  const { reads, html, head } = JSON.parse(result) as { reads: number; html: string[]; head: string }
  const script = new DOMParser().parseFromString(head, 'text/html').querySelector('script')!
  runInThisContext(script.textContent!)
  expect(reads).toBe(0)
  const host = document.createElement('div')
  for (const [i, count] of counts.entries()) {
    let created = 0
    let cleaned = 0
    const Child = () => {
      created++
      onCleanup(() => { cleaned++ })
      return <span>child</span>
    }
    host.innerHTML = html[i]!
    expect(host.textContent).toBe('loading'.repeat(count))
    const dispose = hydrate(() => Array.from({ length: count }, () =>
      <ClientOnly fallback="loading"><Child /></ClientOnly>,
    ), host)
    expect(host.textContent).toBe('child'.repeat(count))
    expect(created).toBe(count)
    expect(cleaned).toBe(0)
    dispose()
    expect(cleaned).toBe(count)
    const unmount = render(() => <ClientOnly fallback={<span>loading</span>}><Child /></ClientOnly>, host)
    expect(host.textContent).toBe('child')
    expect(created).toBe(count + 1)
    unmount()
    expect(cleaned).toBe(count + 1)
  }
})
