import { fragment } from './references'

// 详情页的正文显示：<kxed-rich-html data-html data-css>。内容放进 Shadow DOM，文章自带的样式出不去。
// position: fixed 要靠宿主外面那层 .kxed-rich-html-frame 关住，宿主自己的样式会被文章里的 :host 改掉。
export function defineRichHtml() {
  if (customElements.get('kxed-rich-html')) return
  customElements.define(
    'kxed-rich-html',
    class extends HTMLElement {
      static observedAttributes = ['data-html', 'data-css']

      connectedCallback() {
        this.paint()
      }

      attributeChangedCallback() {
        if (this.isConnected) this.paint()
      }

      private paint() {
        const root = this.shadowRoot ?? this.attachShadow({ mode: 'open' })
        const style = document.createElement('style')
        style.textContent = this.dataset.css ?? ''
        const content = fragment(this.dataset.html ?? '')
        for (const link of content.querySelectorAll('a[target="_blank" i]')) link.setAttribute('rel', 'noopener noreferrer')
        root.replaceChildren(style, content)
      }
    },
  )
}
