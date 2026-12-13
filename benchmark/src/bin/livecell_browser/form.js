(() => {
  const scripts = new Map()
  for (const script of document.scripts) {
    if (!script.src) continue
    const file = new URL(script.src).pathname.split('/').pop()
    if (file !== 'runtime.js' && !file.startsWith('kxed-')) continue
    const entry = performance.getEntriesByName(script.src, 'resource').at(-1)
    scripts.set(script.src, {
      file,
      decodedBytes: entry?.decodedBodySize,
      transferBytes: entry?.transferSize,
      ready: file === 'runtime.js' ? !!window.$kxed : script.hasAttribute('data-kxed-ready'),
    })
  }
  const files = [...scripts.values()]
  const phone = document.querySelector('#phone')
  if (phone) {
    phone.value = '13900000001'
    phone.dispatchEvent(new Event('input', { bubbles: true }))
  }
  const complete = files.some(({ file }) => file === 'runtime.js') &&
    files.some(({ file }) => file === 'kxed-form-widgets.js') &&
    files.every(({ decodedBytes, ready }) => decodedBytes > 0 && ready) &&
    !!document.querySelector('[data-livecell-cascader]') &&
    !!document.querySelector('[data-kxed-number-step]') &&
    !!document.querySelector('#tags') &&
    document.querySelector('#phone-value')?.value === '13900000001' &&
    typeof window.Kxed?.syncCarriers === 'function'
  const decodedBytes = files.reduce((sum, file) => sum + file.decodedBytes, 0)
  return { files, complete, decodedBytes, withinBudget: complete && decodedBytes <= 220000 }
})()
