async (events, warmup) => {
  const limit = (promise, what) => Promise.race([promise, new Promise((_, reject) => setTimeout(() => reject(new Error(`${what} timed out`)), 5000))])
  const connectedMs = await limit(window.__kxedBench.connected, 'livecell:connected')
  const navigation = performance.getEntriesByType('navigation')[0]
  const runtime = performance.getEntriesByType('resource').find((entry) => /\/runtime[^/]*\.js(\?|$)/.test(entry.name))
  const morphedTo = (expected) =>
    new Promise((resolve) => {
      const observer = new MutationObserver(() => {
        if (document.getElementById('bench-count')?.textContent === expected) {
          observer.disconnect()
          resolve()
        }
      })
      observer.observe(document.body, { subtree: true, childList: true, characterData: true })
    })
  const clicks = []
  for (let index = 1; index <= warmup + events; index += 1) {
    const expected = `count=${index}.`
    await new Promise((resolve) => setTimeout(resolve, Math.random() * 17))
    if (index === warmup + 1) window.__kxedBench.morphs.length = 0
    const morphed = limit(morphedTo(expected), `morph to ${expected}`)
    const started = performance.now()
    document.getElementById('bench-increment').click()
    await morphed
    if (index > warmup) clicks.push(performance.now() - started)
  }
  return {
    connectedMs,
    domContentLoadedMs: navigation ? navigation.domContentLoadedEventEnd : null,
    runtime: runtime ? { url: runtime.name, transferBytes: runtime.transferSize, encodedBytes: runtime.encodedBodySize, decodedBytes: runtime.decodedBodySize } : null,
    clicks,
    morphs: window.__kxedBench.morphs.slice(),
    errors: window.__kxedBench.errors,
  }
}
