import { flushPromises, mount } from '@vue/test-utils'
import { createPinia } from 'pinia'
import { encode } from 'uqr'
import { afterEach, beforeEach, expect, test, vi } from 'vitest'

import type { Device, Discovery, Https } from './api/generated'
import App from './App.vue'
import { router } from './router'
import { newVuetify } from './vuetify'

const plug: Device = {
  id: 'plug 1',
  category: 'plug',
  kind: 'shelly_plug',
  name: 'Prise 1',
  model: 'PlugMG3',
  address: '192.0.2.1',
  port: 80,
  seen: true,
  last_seen: 1_700_000_000,
}

let service: { added: Device[]; discovered: Device[]; discovery: Discovery; https?: Https; broken: boolean }
let tellChange: () => void
let app: ReturnType<typeof mount>
let setSystem: (dark: boolean) => void

beforeEach(() => {
  service = { added: [], discovered: [], discovery: 'running', broken: false }
  localStorage.clear()
  const system = Object.assign(new EventTarget(), { matches: false })
  setSystem = (dark) => {
    system.matches = dark
    system.dispatchEvent(new Event('change'))
  }
  vi.stubGlobal('matchMedia', (query: string) =>
    query.includes('color-scheme') ? system : Object.assign(new EventTarget(), { matches: false }),
  )
  vi.stubGlobal('visualViewport', new EventTarget())
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  )
  vi.stubGlobal(
    'EventSource',
    class {
      onmessage = () => {}
      constructor() {
        tellChange = () => this.onmessage()
      }
      close() {}
    },
  )
  vi.stubGlobal('fetch', async (url: string, init: RequestInit) => {
    if (url === '/api/status') {
      const { discovery, https = null } = service
      return Response.json({ version: '1', uptime_seconds: 1, discovery, https })
    }
    if (init.method === 'POST' || init.method === 'DELETE') {
      if (service.broken) return new Response('', { status: 500 })
      const adding = init.method === 'POST'
      if (adding) expect(JSON.parse(String(init.body))).toEqual({ id: plug.id })
      else expect(url).toBe('/api/devices/plug%201')
      service.added = adding ? [plug] : []
      service.discovered = adding ? [] : [plug]
      return adding ? Response.json(plug, { status: 201 }) : new Response(null, { status: 204 })
    }
    return Response.json(url === '/api/devices' ? service.added : service.discovered)
  })
})

afterEach(() => {
  app.unmount()
  vi.unstubAllGlobals()
})

async function open(path: string) {
  await router.push(path)
  app = mount(App, {
    attachTo: document.body,
    global: { plugins: [createPinia(), router, newVuetify()] },
  })
  await flushPromises()
}

async function click(label: string) {
  const buttons = [...document.querySelectorAll('button')].reverse()
  buttons.find((button) => button.textContent.trim() === label)!.click()
  await flushPromises()
}

test('the empty home links to the discovery', async () => {
  await open('/')
  expect(app.get('main').text()).toContain('Aucun appareil pour l’instant.')
  expect(app.get('main a').attributes('href')).toBe('/decouverte')
})

test('a discovered device is added to its section of the home', async () => {
  service.discovered = [plug]
  await open('/decouverte')
  expect(app.get('main').text()).toContain('192.0.2.1')
  await click('Ajouter')
  expect(app.get('main').text()).toContain('Aucun nouvel appareil trouvé.')
  await router.push('/')
  await flushPromises()
  expect(app.findAll('h2').map((title) => title.text())).toEqual(['Prises'])
  expect(app.get('li').text()).toContain('Prise 1')
})

test('a device is removed once confirmed', async () => {
  service.added = [plug]
  await open('/')
  await click('Retirer')
  await click('Annuler')
  expect(service.added).toEqual([plug])
  await click('Retirer')
  await click('Confirmer')
  expect(app.get('main').text()).toContain('Aucun appareil pour l’instant.')
})

test('a device that is not seen says when it was', async () => {
  service.added = [{ ...plug, seen: false }]
  await open('/')
  expect(app.get('li').classes()).toContain('unseen')
  expect(app.get('li').text()).toContain('Vu pour la dernière fois le')
  expect(app.get('li').text()).toContain('2023')
})

test('a device that appears shows up without a reload', async () => {
  service.discovery = 'searching'
  await open('/decouverte')
  expect(app.get('main').text()).toContain('Recherche des appareils…')
  service.discovered = [plug]
  tellChange()
  await flushPromises()
  expect(app.get('li').text()).toContain('Prise 1')
})

test('a discovery that cannot start is told', async () => {
  service.discovery = 'failed'
  await open('/decouverte')
  expect(app.get('[role=alert]').text()).toContain('n’a pas pu démarrer')
})

test('adding that fails is told', async () => {
  service.discovered = [plug]
  service.broken = true
  await open('/decouverte')
  await click('Ajouter')
  expect(app.get('[role=alert]').text()).toBe('Prise 1 n’a pas pu être ajouté.')
})

test('a page that is loading, or whose service does not answer, says so', async () => {
  vi.stubGlobal('fetch', () => new Promise(() => {}))
  await open('/')
  expect(app.get('main').text()).toContain('Chargement…')
  app.unmount()
  vi.stubGlobal('fetch', () => Promise.reject(new Error()))
  await open('/')
  expect(app.get('[role=alert]').text()).toBe('Le service ne répond pas.')
})

const shownTheme = () => /color-scheme: (\w+)/.exec(document.head.textContent)![1]
const themes = () =>
  app.findAll<HTMLInputElement>('input[type=radio]').map((radio) => radio.element.checked)

async function pick(title: string) {
  const labels = app.findAll('label')
  const label = labels.find((label) => label.text() === title)!
  await app.get(`[id="${label.attributes('for')}"]`).setValue(true)
  await flushPromises()
}

test('the theme follows the system by default', async () => {
  await open('/')
  expect(shownTheme()).toBe('light')
  setSystem(true)
  await flushPromises()
  expect(shownTheme()).toBe('dark')
  await router.push(app.get('nav a[href="/parametres"]').attributes('href')!)
  await flushPromises()
  expect(themes()).toEqual([true, false, false])
})

test('the theme picked holds on every page and after a reload', async () => {
  await open('/parametres')
  await pick('Sombre')
  expect(shownTheme()).toBe('dark')
  await router.push('/')
  await flushPromises()
  expect(shownTheme()).toBe('dark')
  app.unmount()
  await open('/parametres')
  expect(shownTheme()).toBe('dark')
  expect(themes()).toEqual([false, false, true])
  await pick('Clair')
  setSystem(true)
  await flushPromises()
  expect(shownTheme()).toBe('light')
})

test('going back to the default theme follows the system again', async () => {
  localStorage.setItem('theme', 'light')
  setSystem(true)
  await open('/parametres')
  expect(shownTheme()).toBe('light')
  await pick('Par défaut')
  expect(shownTheme()).toBe('dark')
  setSystem(false)
  await flushPromises()
  expect(shownTheme()).toBe('light')
})

test('a browser that keeps nothing, or something else, has the default theme', async () => {
  localStorage.setItem('theme', 'purple')
  await open('/parametres')
  expect(themes()).toEqual([true, false, false])
  app.unmount()
  const refuse = () => {
    throw new Error('refused')
  }
  vi.stubGlobal('localStorage', { getItem: refuse, setItem: refuse, clear() {} })
  await open('/parametres')
  await pick('Sombre')
  expect(shownTheme()).toBe('dark')
})

test('the text of a device is never cut', async () => {
  service.added = [{ ...plug, seen: false }]
  await open('/')
  const cut = /-line$|text-truncate|v-list-item-(sub)?title/
  for (const element of app.findAll('li, li *')) {
    expect(element.classes().filter((name) => cut.test(name))).toEqual([])
  }
})

test.each(['ArrowDown', 'ArrowUp', 'Home', 'End'])('%s scrolls from a button', async (key) => {
  service.added = [plug, { ...plug, id: 'plug 2' }]
  await open('/')
  const button = app.get<HTMLElement>('li button').element
  button.focus()
  const event = new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true })
  button.dispatchEvent(event)
  expect(event.defaultPrevented).toBe(false)
  expect(document.activeElement).toBe(button)
})

test('the theme picked in another tab applies here too', async () => {
  await open('/parametres')
  localStorage.setItem('theme', 'dark')
  window.dispatchEvent(new StorageEvent('storage', { key: 'theme' }))
  await flushPromises()
  expect(shownTheme()).toBe('dark')
  expect(themes()).toEqual([false, false, true])
})

const secure = () => app.findAll('.v-card').at(-1)!

test('the settings tell that the secure access is not configured', async () => {
  await open('/parametres')
  expect(secure().text()).toContain('Non configuré')
  expect(secure().text()).toContain('[https]')
})

test('the settings follow the certificate from its request to its address', async () => {
  service.https = { address: null, expires: null, failures: [] }
  await open('/parametres')
  expect(secure().text()).toContain('Certificat en cours d’obtention…')
  const address = 'https://home.example.org:8443'
  service.https = { address, expires: 4_000_000_000, failures: [] }
  tellChange()
  await flushPromises()
  expect(secure().get('a').attributes('href')).toBe(address)
  expect(secure().text()).toContain('Certificat valable jusqu’au 2 oct. 2096')
  expect(secure().text()).not.toContain('en cours')
})

test('the settings tell what failed, when it is tried again, and the address still valid', async () => {
  const address = 'https://home.example.org:8443'
  const failure = { step: 'certificate', message: 'deSEC asks to wait', retry: 4_000_000_000 } as const
  service.https = { address, expires: 4_100_000_000, failures: [failure] }
  await open('/parametres')
  const alert = secure().get('[role=alert]').text()
  expect(alert).toContain('Le certificat n’a pas pu être obtenu.')
  expect(alert).toContain('Détail technique : deSEC asks to wait')
  expect(secure().get('[lang=en]').text()).toBe('deSEC asks to wait')
  expect(alert).toContain('Nouvel essai le 2 oct. 2096')
  expect(secure().get('a').attributes('href')).toBe(address)
})

test('the settings tell that the certificate has expired', async () => {
  service.https = { address: null, expires: 1_700_000_000, failures: [] }
  await open('/parametres')
  expect(secure().text()).toContain('Certificat expiré le')
  expect(secure().find('a').exists()).toBe(false)
})

test('the bar of the phone follows the theme picked, else that of the system', async () => {
  document.head.innerHTML = '<meta name="theme-color">'
  const bar = () => document.querySelector<HTMLMetaElement>('meta[name=theme-color]')!.content
  await open('/parametres')
  expect(bar()).toBe('#ffffff')
  setSystem(true)
  await flushPromises()
  expect(bar()).toBe('#1a2121')
  await app.get('input[value=light]').setValue()
  await flushPromises()
  expect(bar()).toBe('#ffffff')
  await app.get('input[value=dark]').setValue()
  await flushPromises()
  expect(bar()).toBe('#1a2121')
})

test('a service that does not answer is told, and nothing seems to load', async () => {
  vi.stubGlobal('fetch', async () => {
    throw new TypeError('network')
  })
  for (const path of ['/', '/decouverte']) {
    await open(path)
    expect(app.get('main').text()).toContain('Le service ne répond pas.')
    expect(app.find('[role=progressbar]').exists()).toBe(false)
    app.unmount()
  }
  await open('/')
})

test.each(['/api/status', '/api/devices', '/api/discovered'])(
  'a failed load of %s is asked again until it answers, then no more',
  async (failing) => {
    vi.useFakeTimers()
    try {
      const answer = fetch
      let broken = true
      let calls = 0
      vi.stubGlobal('fetch', async (url: string, init: RequestInit) => {
        calls += 1
        if (broken && url === failing) throw new DOMException('late', 'TimeoutError')
        return answer(url, init)
      })
      service.added = [plug]
      await open('/')
      await vi.advanceTimersByTimeAsync(4000)
      expect(calls).toBeGreaterThan(6)
      broken = false
      await vi.advanceTimersByTimeAsync(2000)
      expect(app.find('[role=alert]').exists()).toBe(false)
      expect(app.get('main').text()).toContain('Prise 1')
      expect(app.get('footer').text()).toBe('Version 1')
      calls = 0
      await vi.advanceTimersByTimeAsync(20_000)
      expect(calls).toBe(0)
      broken = true
      tellChange()
      await vi.advanceTimersByTimeAsync(1000)
      app.unmount()
      calls = 0
      await vi.advanceTimersByTimeAsync(20_000)
      expect(calls).toBe(0)
      broken = false
    } finally {
      vi.useRealTimers()
    }
    await open('/')
  },
)

const shownCode = () => app.find('[aria-label="QR code de l’adresse sécurisée"]')

test('the settings show a code of the secure address, black on white in every theme', async () => {
  for (const [address, theme] of [
    ['https://home.example.org:8443', 'light'],
    ['https://maison.example.net', 'dark'],
  ] as const) {
    localStorage.setItem('theme', theme)
    service.https = { address, expires: 4_000_000_000, failures: [] }
    await open('/parametres')
    const code = shownCode()
    const { data, size } = encode(address, { ecc: 'M', border: 4 })
    const drawn = code.get('path').attributes('d')!.matchAll(/M(\d+) (\d+)h1v1h-1z/g)
    const dark = data.flatMap((row, y) => row.flatMap((is, x) => (is ? [`${x} ${y}`] : [])))
    expect([...drawn].map(([, x, y]) => `${x} ${y}`)).toEqual(dark)
    expect(code.attributes('viewBox')).toBe(`0 0 ${size} ${size}`)
    expect(code.get('path').attributes('fill')).toBe('#000')
    expect(code.get('rect').attributes('fill')).toBe('#fff')
    app.unmount()
  }
  await open('/')
})

test.each([
  ['not configured', null],
  ['being obtained', { address: null, expires: null, failures: [] }],
  ['expired', { address: null, expires: 1_700_000_000, failures: [] }],
])('without a secure address, %s, the settings show no code', async (_state, https) => {
  service.https = https as Https | undefined
  await open('/parametres')
  expect(app.text()).toContain('Accès sécurisé')
  expect(shownCode().exists()).toBe(false)
})
