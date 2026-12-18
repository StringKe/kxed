import { createComponent } from 'solid-js'
import { generateHydrationScript, renderToStream } from '@solidjs/web'
import { ClientOnly } from '@kxed/solid'

let reads = 0
const html = []
for (const count of process.argv.slice(2).map(Number)) {
  html.push(await renderToStream(() => Array.from({ length: count }, () =>
    createComponent(ClientOnly, {
      fallback: 'loading',
      get children() {
        reads++
        return 'child'
      },
    }),
  )))
}
console.log(JSON.stringify({ reads, html, head: generateHydrationScript() }))
