;(function () {
  function enhance() {
    document.querySelectorAll('[data-site-proof-modes], [data-site-plugin-filter]').forEach(function (control) {
      control.hidden = false
    })
  }

  document.addEventListener('DOMContentLoaded', enhance)
  window.addEventListener('kxed:message.received', enhance)

  function requestFor(form, query) {
    if (form.elements.protocol.value === 'rpc') {
      return {
        url: '/_rpc/docs.search',
        protocol: 'RPC',
        options: {
          method: 'POST',
          headers: { 'content-type': 'application/json' },
          body: JSON.stringify({ query: query }),
        },
        label: 'POST /_rpc/docs.search',
      }
    }
    return {
      url: form.getAttribute('action') + '?query=' + encodeURIComponent(query),
      protocol: 'REST',
      options: { method: 'GET' },
      label: 'GET /api/docs/search',
    }
  }

  document.addEventListener('change', function (event) {
    var field = event.target
    if (!(field instanceof HTMLInputElement) || field.name !== 'protocol' || !field.form?.matches('[data-site-proof-form]')) return
    field.form.querySelector('[data-site-proof-endpoint]').textContent = requestFor(field.form, '').label
    clearResult(field.form)
  })

  function clearResult(form) {
    var proof = form.closest('.site-proof')
    proof.querySelector('[data-site-proof-status]').textContent = '尚未发送请求'
    proof.querySelector('[data-site-proof-output]').textContent = ''
  }

  document.addEventListener('submit', async function (event) {
    var form = event.target
    if (!(form instanceof HTMLFormElement) || !form.matches('[data-site-proof-form]')) return
    event.preventDefault()
    var submit = form.querySelector('button[type="submit"]')
    if (submit.disabled) return
    var status = form.closest('.site-proof').querySelector('[data-site-proof-status]')
    var output = form.closest('.site-proof').querySelector('[data-site-proof-output]')
    var field = form.elements.query
    var modes = form.querySelector('[data-site-proof-modes]')
    var query = field.value.trim()
    if (!query) {
      status.textContent = '请输入搜索关键词'
      field.focus()
      return
    }

    var request = requestFor(form, query)
    form.querySelector('[data-site-proof-endpoint]').textContent = request.label
    submit.disabled = true
    modes.disabled = true
    field.readOnly = true
    status.textContent = '正在请求'
    output.textContent = ''
    try {
      request.options.signal = AbortSignal.timeout(10000)
      var response = await fetch(request.url, request.options)
      var body = await response.text()
      status.textContent = request.protocol + ' · HTTP ' + response.status + (response.ok ? '' : ' · 请求失败')
      try {
        output.textContent = JSON.stringify(JSON.parse(body), null, 2)
      } catch (_) {
        output.textContent = response.ok ? '响应不是 JSON。' : '服务暂时不可用，请稍后重试。'
      }
    } catch (_) {
      status.textContent = '服务器未响应，请重试'
    } finally {
      submit.disabled = false
      modes.disabled = false
      field.readOnly = false
    }
  })

  document.addEventListener('input', function (event) {
    var input = event.target
    if (!(input instanceof HTMLInputElement)) return
    if (input.id === 'proof-query') {
      clearResult(input.form)
      return
    }
    if (input.id !== 'plugin-filter') return

    var directory = input.closest('[data-site-plugin-directory]')
    var query = input.value.trim().toLowerCase().split(/\s+/).filter(Boolean)
    var count = 0
    directory.querySelectorAll('[data-site-plugin-group]').forEach(function (group) {
      var matches = 0
      group.querySelectorAll('[data-site-plugin-item]').forEach(function (item) {
        var text = (item.textContent + ' ' + item.dataset.sitePluginFeatures).toLowerCase()
        var visible = query.every(function (term) { return text.includes(term) })
        item.hidden = !visible
        if (visible) matches += 1
      })
      group.hidden = matches === 0
      count += matches
    })
    directory.querySelector('[data-site-plugin-topics]').hidden = query.length > 0
    directory.querySelector('[data-site-plugin-status]').textContent = query.length === 0
      ? ''
      : count === 0 ? '没有匹配的插件。试试插件名或 Cargo feature。' : '找到 ' + count + ' 个插件'
  })
})()
