import { flushPromises, mount } from '@vue/test-utils'
import { createPinia } from 'pinia'
import { encode } from 'uqr'
import { afterEach, beforeEach, expect, test, vi } from 'vitest'

import { useDevicesStore } from './stores/devices'
import type { Device, Discovery, Https, PortCheck, Rule, Settings } from './api/generated'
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

const filledIn = {
  on: true,
  dns: 'desec',
  name: 'home.example.org',
  zone: 'example.org',
  has_token: true,
  port: 8443,
  staging: false,
  reach: 'home',
} as const

let service: {
  added: Device[]
  discovered: Device[]
  discovery: Discovery
  https?: Https
  settings: Settings
  /** The status and the body of the answers to the changes of the settings, or the new ones. */
  answer: (asked: string, body: unknown) => [number, unknown]
  asked: [string, unknown][]
  /** The status and the body of the answers of deSEC, through homebeat, to each token. */
  domains: (token: string | null) => [number, unknown] | Promise<[number, unknown]>
  tokens: (string | null)[]
  port: (port: number) => PortCheck
  rule?: Rule
  broken: boolean
  /** The password asked, and whether this device gave it. */
  password?: string
  signedIn: boolean
}
let tellChange: () => void
let app: ReturnType<typeof mount>
let setSystem: (dark: boolean) => void

beforeEach(() => {
  service = {
    added: [],
    discovered: [],
    discovery: 'running',
    settings: { http_port: 8080, has_password: false },
    answer: () => [200, service.settings],
    asked: [],
    domains: () => [200, []],
    tokens: [],
    port: () => ({}),
    broken: false,
    signedIn: false,
  }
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
    if (url === '/api/session') {
      if (init.method === 'DELETE') service.signedIn = false
      else if (JSON.parse(String(init.body)).password === service.password) service.signedIn = true
      else return new Response('', { status: 401 })
      return new Response(null, { status: 204 })
    }
    if (service.password && !service.signedIn) return new Response('', { status: 401 })
    if (url === '/api/status') {
      const { discovery, https = null, rule = null, signedIn: signed_in } = service
      return Response.json({ version: '1', uptime_seconds: 1, discovery, https, rule, signed_in })
    }
    if (url === '/api/settings/secure/domains') {
      const { token } = JSON.parse(String(init.body))
      service.tokens.push(token)
      const [status, answer] = await service.domains(token)
      return Response.json(answer, { status })
    }
    if (url.startsWith('/api/settings/secure/ports/'))
      return Response.json(service.port(Number(url.split('/').at(-1))))
    if (url.startsWith('/api/settings')) {
      if (init.method === 'GET') return Response.json(service.settings)
      const asked = `${init.method} ${url}`
      const body = init.body ? JSON.parse(String(init.body)) : undefined
      service.asked.push([asked, body])
      const [status, answer] = service.answer(asked, body)
      return Response.json(answer, { status })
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
  app.get('.v-card').findAll<HTMLInputElement>('input[type=radio]').map((radio) => radio.element.checked)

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

const card = (title: string) =>
  app.findAll('.v-card').find((found) => found.find('h2').exists() && found.get('h2').text() === title)!
const secure = () => card('Accès sécurisé')

const field = (label: string) => {
  const labels = app.findAll('label[for]').filter((found) => found.text() === label)
  return app.get<HTMLInputElement>(`#${CSS.escape(labels[0]!.attributes('for')!)}`)
}

test('the secure access is off until it is filled in', async () => {
  await open('/parametres')
  expect(secure().text()).toContain('Désactivé')
  expect(field('Port de l’accès sécurisé').element.value).toBe('8443')
  expect(field('Jeton').attributes('type')).toBe('password')
  expect(secure().text()).toContain('en clair sur le réseau de la maison')

  await field('Nom de homebeat').setValue('home.example.org')
  await field('Domaine créé chez deSEC').setValue('example.org')
  await field('Jeton').setValue('s3cret')
  service.answer = () => [200, { http_port: 8080, has_password: false, secure: filledIn }]
  await click('Activer')
  const { dns, name, zone, port, staging } = filledIn
  expect(service.asked).toEqual([
    ['PUT /api/settings/secure', { dns, name, zone, token: 's3cret', port, staging, reach: 'home', public_port: null, password: null }],
  ])
  expect(field('Jeton').element.value).toBe('')
  expect(secure().text()).toContain('Enregistré : laissez vide pour le garder.')
  expect(app.text()).not.toContain('homebeat s’ouvre maintenant')
})

test('what is wrong is said under its field, and stays typed', async () => {
  await open('/parametres')
  const wrong = [
    { field: 'name', reason: 'invalid' },
    { field: 'zone', reason: 'not_in_zone' },
    { field: 'token', reason: 'missing' },
    { field: 'port', reason: 'taken' },
  ]
  service.answer = () => [422, wrong]
  await field('Nom de homebeat').setValue('maison')
  await click('Activer')
  const said = (label: string) =>
    app.findAll('.v-input').find((input) => input.find('label').text() === label)!.text()
  expect(said('Nom de homebeat')).toContain('Ce n’est pas un nom de domaine.')
  expect(said('Domaine créé chez deSEC')).toContain('Le nom ne se termine pas par ce domaine.')
  expect(said('Jeton')).toContain('Donnez le jeton de ce service.')
  expect(said('Port de l’accès sécurisé')).toContain('Ce port est déjà pris sur la machine.')
  expect(field('Nom de homebeat').element.value).toBe('maison')

  service.answer = () => [500, null]
  await click('Activer')
  expect(app.text()).toContain('Les réglages n’ont pas pu être enregistrés.')
})

test('another port for the secure access warns, then gives the address to open', async () => {
  service.https = { address: 'https://home.example.org:8443', expires: 4_000_000_000, failures: [] }
  service.settings = { http_port: 8080, has_password: false, secure: filledIn }
  await open('/parametres')
  expect(secure().text()).not.toContain('L’adresse va changer')
  await field('Port de l’accès sécurisé').setValue('9443')
  expect(secure().text()).toContain('les applications installées')
  expect(secure().text()).not.toContain('cinq par semaine')
  service.answer = () => [200, { http_port: 8080, has_password: false, secure: { ...filledIn, port: 9443 } }]
  const enregistrer = secure().findAll('button').find((button) => button.text() === 'Enregistrer')!
  await enregistrer.trigger('submit')
  await flushPromises()
  expect(service.asked[0]![1]).toMatchObject({ port: 9443, token: null })
  const link = app.get('a[href="https://home.example.org:9443/parametres"]')
  expect(link.text()).toBe('https://home.example.org:9443')
  await field('Nom de homebeat').setValue('other.example.org')
  expect(secure().text()).toContain('cinq par semaine')
})

test('test certificates warn that they replace the one in use', async () => {
  service.settings = { http_port: 8080, has_password: false, secure: filledIn }
  await open('/parametres')
  await secure().get('input[type=checkbox]').setValue(true)
  expect(secure().text()).toContain('ne s’ouvriront plus avec un certificat de test')
  expect(secure().text()).not.toContain('L’adresse va changer')
  await secure().get('input[type=checkbox]').setValue(false)
  expect(secure().text()).not.toContain('Un autre certificat')
})

test('another name gives the simple address until its certificate is there', async () => {
  service.https = { address: 'https://home.example.org:8443', expires: 4_000_000_000, failures: [] }
  service.settings = { http_port: 8080, has_password: false, secure: filledIn }
  await open('/parametres')
  const name = 'other.example.org'
  service.answer = () => [200, { http_port: 8080, has_password: false, secure: { ...filledIn, name } }]
  await field('Nom de homebeat').setValue(name)
  await secure().get('form').trigger('submit')
  await flushPromises()
  expect(app.text()).toContain(`https://${name}:8443 une fois son certificat obtenu`)
  expect(app.find(`a[href^="https://${name}"]`).exists()).toBe(false)
  expect(app.find(`a[href="http://${location.hostname}:8080/parametres"]`).exists()).toBe(true)
})

test('an address that waits for the box or for the name is not said to be open', async () => {
  service.https = { address: 'https://home.example.org:8443', expires: 4_000_000_000, failures: [] }
  const home = { ...filledIn, public_port: null }
  const internet = { ...home, reach: 'internet', public_port: 443 } as const
  const asked = { http_port: 8080, has_password: true }
  service.settings = { ...asked, secure: home }
  await open('/parametres')
  for (const [after, said] of [
    [internet, 'https://home.example.org une fois que la règle de la box y mène'],
    [{ ...internet, port: 9443 }, 'https://home.example.org une fois que la règle de la box'],
    [{ ...home, port: 9443 }, 'https://home.example.org:9443 d’ici une heure'],
    [home, 'maintenant à l’adresse https://home.example.org:8443'],
  ] as const) {
    service.settings = { ...asked, secure: after }
    service.answer = () => [200, service.settings]
    await secure().get('form').trigger('submit')
    await flushPromises()
    expect(app.text().replace(/\s+/g, ' ')).toContain(said)
  }
})

test('another port behind the box asks for another rule', async () => {
  const internet = { ...filledIn, reach: 'internet', public_port: 443 } as const
  service.settings = { http_port: 8080, has_password: true, secure: internet }
  await open('/parametres')
  expect(secure().text()).not.toContain('La règle de la box')
  await field('Port de l’accès sécurisé').setValue('9443')
  expect(secure().text()).toContain('devra mener le port 443 au port 9443')
  expect(secure().text()).not.toContain('L’adresse va changer')
  await field('Port de l’accès sécurisé').setValue('8443')
  await field('Port ouvert sur la box').setValue('444')
  expect(secure().text()).toContain('devra mener le port 444 au port 8443')
})

test('a token to change where the name does not open has another way', async () => {
  const token_address = 'https://home.example.org:8443'
  const asked = { http_port: 8080, has_password: true, token_address }
  service.settings = { ...asked, secure: filledIn }
  await open('/parametres')
  expect(secure().text()).not.toContain('ne s’ouvre pas de la maison')
  service.settings = { ...asked, secure: { ...filledIn, reach: 'internet' } }
  tellChange()
  await flushPromises()
  expect(secure().text()).toContain('Si elle ne s’ouvre pas de la maison')
})

test('from the internet, the simple address is the one of the machine', async () => {
  service.https = {
    address: `https://${location.hostname}`,
    expires: 4_000_000_000,
    failures: [],
    internet: {
      public_address: '203.0.113.1',
      public_port: 443,
      local_address: '192.0.2.7',
      local_port: 8443,
    },
  }
  const secure = { ...filledIn, name: location.hostname, reach: 'internet' } as const
  service.settings = { http_port: 8080, has_password: true, secure }
  await open('/parametres')
  service.settings = { http_port: 8090, has_password: true, secure }
  service.answer = () => [200, service.settings]
  await field('Port de l’accès simple').setValue('8090')
  await card('Accès simple').get('form').trigger('submit')
  await flushPromises()
  const link = 'a[href="http://192.0.2.7:8090/parametres"]'
  expect(app.find(link).exists()).toBe(true)

  service.https = undefined
  tellChange()
  await flushPromises()
  expect(app.find(link).exists()).toBe(true)
})

test('the secure access is turned off, then its token forgotten', async () => {
  service.settings = { http_port: 8080, has_password: false, secure: filledIn }
  await open('/parametres')
  service.answer = () => [200, { http_port: 8080, has_password: false, secure: { ...filledIn, on: false } }]
  await click('Désactiver')
  service.answer = () => [
    200,
    { http_port: 8080, has_password: false, secure: { ...filledIn, on: false, has_token: false } },
  ]
  await click('Oublier le jeton')
  expect(service.asked.map(([asked]) => asked)).toEqual([
    'DELETE /api/settings/secure',
    'DELETE /api/settings/secure/token',
  ])
  expect(app.text()).not.toContain('Oublier le jeton')
  expect(field('Nom de homebeat').element.value).toBe('home.example.org')
})

test('the token is changed from the secure address once it works', async () => {
  const token_address = 'https://home.example.org:8443'
  service.settings = { http_port: 8080, has_password: false, secure: filledIn, token_address }
  await open('/parametres')
  expect(app.findAll('label').map((label) => label.text())).not.toContain('Jeton')
  expect(secure().get('form a').attributes('href')).toBe(`${token_address}/parametres`)

  service.answer = () => [422, [{ field: 'token', reason: 'missing' }]]
  await secure().get('form').trigger('submit')
  await flushPromises()
  expect(secure().text()).toContain('Donnez le jeton de ce service.')
})

test('a token typed before its field went away is not sent', async () => {
  service.settings = { http_port: 8080, has_password: false, secure: filledIn }
  await open('/parametres')
  await field('Jeton').setValue('s3cret')
  service.settings = { ...service.settings, token_address: 'https://home.example.org:8443' }
  tellChange()
  await flushPromises()
  await secure().get('form').trigger('submit')
  await flushPromises()
  expect(service.asked[0]![1]).toMatchObject({ token: null })
})

test('the http port moves, and the page gives the new address', async () => {
  await open('/parametres')
  service.answer = () => [200, { http_port: 8090 }]
  await field('Port de l’accès simple').setValue('8090')
  expect(card('Accès simple').text()).toContain('L’adresse va changer')
  await card('Accès simple').get('form').trigger('submit')
  await flushPromises()
  expect(service.asked).toEqual([['PUT /api/settings/http', { port: 8090 }]])
  const host = location.hostname
  expect(app.get(`a[href="http://${host}:8090/parametres"]`).text()).toBe(`http://${host}:8090`)
})

test('a port that is none is not sent as another', async () => {
  await open('/parametres')
  for (const typed of ['70000', '-1', '1.5', '']) {
    await field('Port de l’accès simple').setValue(typed)
    await card('Accès simple').get('form').trigger('submit')
    await flushPromises()
  }
  expect(service.asked.map(([, body]) => body)).toEqual(Array(4).fill({ port: 0 }))
})

test('the port of the command is told, and the page does not move', async () => {
  service.settings = { http_port: 8080, has_password: false, forced_port: 8081 }
  await open('/parametres')
  expect(card('Accès simple').text()).toContain('lancé sur le port 8081')
  service.answer = () => [200, { http_port: 8090, forced_port: 8081 }]
  await field('Port de l’accès simple').setValue('8090')
  await card('Accès simple').get('form').trigger('submit')
  await flushPromises()
  expect(app.text()).not.toContain('homebeat s’ouvre maintenant')
})

test('what is being typed survives a change told by the service', async () => {
  service.settings = { http_port: 8080, has_password: false, secure: filledIn }
  await open('/parametres')
  await field('Nom de homebeat').setValue('typing.example.org')
  service.settings = { http_port: 8082, has_password: false, secure: { ...filledIn, port: 9443 } }
  tellChange()
  await flushPromises()
  expect(field('Nom de homebeat').element.value).toBe('typing.example.org')
  expect(field('Port de l’accès simple').element.value).toBe('8082')
})

test('a form follows what is saved again after its own save, as the service tidied it', async () => {
  await open('/parametres')
  await field('Nom de homebeat').setValue('Home.Example.org')
  service.settings = { http_port: 8080, has_password: false, secure: filledIn }
  await click('Activer')
  expect(field('Nom de homebeat').element.value).toBe('home.example.org')
  service.settings = { http_port: 8080, has_password: false, secure: { ...filledIn, port: 9443 } }
  tellChange()
  await flushPromises()
  expect(field('Port de l’accès sécurisé').element.value).toBe('9443')
})

test('a page opened with a name that is not trusted says how to reach the settings', async () => {
  const answering = fetch
  vi.stubGlobal('fetch', (url: string, init: RequestInit) =>
    url === '/api/settings' ? Promise.resolve(new Response('', { status: 403 })) : answering(url, init),
  )
  await open('/parametres')
  expect(app.text()).toContain('ouvrez homebeat par l’adresse IP de sa machine')
  expect(app.findAll('form')).toHaveLength(0)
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

test('the password is asked before anything else, then the page asked for opens', async () => {
  service.password = 'correct horse battery'
  service.added = [plug]
  await open('/parametres')
  expect(app.find('nav').exists()).toBe(false)
  expect(app.text()).not.toContain('Thème')
  expect(app.text()).not.toContain('ne répond pas')

  await field('Mot de passe de la maison').setValue('wrong')
  await app.get('form').trigger('submit')
  await flushPromises()
  expect(app.text()).toContain('Ce n’est pas le bon mot de passe.')

  await field('Mot de passe de la maison').setValue(service.password)
  await app.get('form').trigger('submit')
  await flushPromises()
  expect(app.get('h1').text()).toBe('Paramètres')
  await click('Se déconnecter')
  expect(app.get('h1').text()).toBe('Se connecter')
})

test('a device signed out elsewhere is asked the password', async () => {
  service.password = 'correct horse battery'
  service.signedIn = true
  service.added = [plug]
  await open('/')
  expect(app.text()).toContain('Prise 1')
  service.signedIn = false
  tellChange()
  await flushPromises()
  expect(app.text()).toContain('Se connecter')
  expect(app.text()).not.toContain('Prise 1')
})

test('what failed on a device is not told to who is signed out', async () => {
  service.password = 'correct horse battery'
  service.signedIn = true
  service.added = [plug]
  await open('/')
  useDevicesStore().error = 'Prise 1 n’a pas pu être retiré.'
  await flushPromises()
  expect(app.text()).toContain('Prise 1 n’a')
  service.signedIn = false
  tellChange()
  await flushPromises()
  useDevicesStore().error = 'Prise 1 n’a pas pu être retiré.'
  await flushPromises()
  expect(app.text()).not.toContain('Prise 1')
  await field('Mot de passe de la maison').setValue(service.password)
  await app.get('form').trigger('submit')
  await flushPromises()
  expect(app.text()).not.toContain('Prise 1 n’a')
})

test('a password refused for a while, or not looked at, says why', async () => {
  service.password = 'correct horse battery'
  await open('/')
  const answering = fetch
  const answers = [
    () => Response.json({ retry: 4_000_000_000 }, { status: 429 }),
    () => Promise.reject(new TypeError('network')),
  ]
  vi.stubGlobal('fetch', async (url: string, init: RequestInit) =>
    url === '/api/session' ? answers.shift()!() : answering(url, init),
  )
  for (const said of ['Trop d’essais. Un autre sera possible le 2 oct. 2096', 'ne répond pas']) {
    await app.get('form').trigger('submit')
    await flushPromises()
    expect(app.text()).toContain(said)
  }
})

test('the internet asks for a password, and gives the rule to set on the box', async () => {
  service.settings = { http_port: 8080, has_password: false, secure: filledIn }
  await open('/parametres')
  expect(secure().text()).not.toContain('Port ouvert sur la box')
  await pick('D’internet aussi, avec un mot de passe')
  expect(secure().text()).toContain('une heure à suivre')
  service.answer = () => [422, [{ field: 'password', reason: 'missing' }]]
  await secure().get('form').trigger('submit')
  await flushPromises()
  expect(secure().text()).toContain('sans lui, homebeat ne s’ouvre pas à internet')

  await field('Mot de passe de la maison').setValue('correct horse battery')
  await field('Port ouvert sur la box').setValue('443')
  const internet = { ...filledIn, reach: 'internet', public_port: 443 } as const
  service.settings = { http_port: 8080, has_password: true, secure: internet }
  service.answer = () => [200, service.settings]
  await secure().get('form').trigger('submit')
  await flushPromises()
  expect(service.asked.at(-1)![1]).toMatchObject({
    reach: 'internet',
    public_port: 443,
    password: 'correct horse battery',
  })
  expect(field('Mot de passe de la maison').element.value).toBe('')
  expect(secure().text()).toContain('Un autre déconnecte tous les appareils')
  expect(app.text()).toContain('https://home.example.org une fois son certificat obtenu')

  service.https = {
    address: 'https://home.example.org',
    expires: 4_000_000_000,
    failures: [],
    internet: { public_address: null, public_port: 443, local_address: '192.0.2.7', local_port: 8443 },
  }
  tellChange()
  await flushPromises()
  expect(secure().text()).toContain('Recherche de l’adresse publique')
  service.https.internet!.public_address = '203.0.113.1'
  tellChange()
  await flushPromises()
  const said = secure().text().replace(/\s+/g, ' ')
  expect(said).toContain('à l’adresse publique 203.0.113.1')
  expect(said).toContain('menez le port 443 (TCP) au port 8443 de 192.0.2.7')

  await pick('De la maison seulement')
  expect(secure().text()).toContain('Retirez aussi de la box la règle')
})

const typeToken = async (typed: string) => {
  await field('Jeton').setValue(typed)
  await flushPromises()
}
const [NAME, DOMAIN, TOKEN] = ['Nom de homebeat', 'Domaine créé chez deSEC', 'Jeton']
const ALIAS = 'Alias DuckDNS'
const typedIn = () => [field(DOMAIN).element.value, field(NAME).element.value]

test('the token comes first, and gives the domain and a name', async () => {
  service.domains = () => [200, ['example.org']]
  await open('/parametres')
  const labels = secure().findAll('label').map((label) => label.text())
  expect(labels.indexOf(TOKEN)).toBeLessThan(labels.indexOf(DOMAIN))
  expect(labels.indexOf(DOMAIN)).toBeLessThan(labels.indexOf(NAME))
  await typeToken(' s3cret ')
  expect(service.tokens).toEqual(['s3cret'])
  expect(typedIn()).toEqual(['example.org', 'homebeat.example.org'])
  expect(service.asked).toEqual([])
})

test('a token is looked up once pasted, and not while it is typed', async () => {
  await open('/parametres')
  const input = field(TOKEN)
  input.element.value = 's3c'
  await input.trigger('input')
  await flushPromises()
  expect(service.tokens).toEqual([])
  await input.trigger('paste')
  input.element.value = 's3cret'
  await input.trigger('input')
  await flushPromises()
  await input.trigger('change')
  await flushPromises()
  expect(service.tokens).toEqual(['s3cret'])
  await pick('DuckDNS')
  await typeToken('other')
  expect(service.tokens).toEqual(['s3cret'])
  expect(app.findAll('label').map((label) => label.text())).not.toContain(DOMAIN)
})

test('several domains are offered, and the one picked gives the name', async () => {
  service.domains = () => [200, ['one.example', 'two.example']]
  await open('/parametres')
  await typeToken('s3cret')
  expect(secure().text()).toContain('Choisissez l’un de vos domaines')
  expect(typedIn()).toEqual(['', ''])
  await field(DOMAIN).trigger('mousedown')
  await field(DOMAIN).trigger('keydown', { key: 'ArrowDown' })
  await flushPromises()
  const offered = [...document.querySelectorAll<HTMLElement>('.v-overlay .v-list-item')]
  expect(offered.map((item) => item.textContent)).toEqual(['one.example', 'two.example'])
  offered[1]!.click()
  await flushPromises()
  expect(typedIn()).toEqual(['two.example', 'homebeat.two.example'])
  await field(DOMAIN).setValue('one.example')
  expect(typedIn()).toEqual(['one.example', 'homebeat.one.example'])
})

test('what is typed or saved is not replaced by what is looked up', async () => {
  service.domains = () => [200, ['two.example', 'one.example']]
  await open('/parametres')
  await field(NAME).setValue('maison.one.example')
  await typeToken('s3cret')
  expect(typedIn()).toEqual(['one.example', 'maison.one.example'])
  await field(DOMAIN).setValue('two.example')
  await typeToken('another')
  expect(typedIn()).toEqual(['two.example', 'maison.one.example'])
  app.unmount()

  service.domains = () => [200, ['other.example']]
  service.settings = { http_port: 8080, has_password: false, secure: filledIn }
  await open('/parametres')
  await field(DOMAIN).trigger('focus')
  await flushPromises()
  expect(service.tokens).toEqual(['s3cret', 'another', null])
  expect(typedIn()).toEqual(['example.org', 'home.example.org'])
  await field(DOMAIN).trigger('blur')
  await field(DOMAIN).trigger('focus')
  await flushPromises()
  expect(service.tokens.length).toBe(3)
})

test('a token without domains, refused, or deSEC out of reach is told', async () => {
  await open('/parametres')
  await typeToken('empty')
  expect(secure().text()).toContain('Ce jeton ne donne aucun domaine')
  service.domains = () => [422, [{ field: 'token', reason: 'unknown' }]]
  await typeToken('wrong')
  expect(secure().text()).toContain('deSEC ne connaît pas ce jeton')
  service.domains = () => [502, null]
  await typeToken('right')
  expect(secure().text()).not.toContain('deSEC ne connaît pas ce jeton')
  expect(secure().text()).toContain('deSEC ne répond pas')
  await field(DOMAIN).setValue('example.org')
  expect(typedIn()).toEqual(['example.org', ''])
  expect(service.asked).toEqual([])
})

test('domains that come once the form is saved change nothing in it', async () => {
  let answer = (_: [number, unknown]) => {}
  service.domains = () => new Promise((resolve) => (answer = resolve))
  await open('/parametres')
  await typeToken('s3cret')
  expect(secure().text()).toContain('Recherche de vos domaines')
  const secureNow = { ...filledIn, zone: null }
  service.answer = () => [200, { http_port: 8080, has_password: false, secure: secureNow }]
  await click('Activer')
  answer([200, ['example.org']])
  await flushPromises()
  expect(typedIn()).toEqual(['', 'home.example.org'])
})

test('a port the machine cannot give is told before saving, with a free one', async () => {
  vi.useFakeTimers()
  try {
    const checked: number[] = []
    service.port = (port) => {
      checked.push(port)
      return port === 9443 ? { problem: 'taken', free: 9444 } : {}
    }
    service.settings = { http_port: 8080, has_password: false, secure: filledIn }
    await open('/parametres')
    const type = async (port: string) => {
      await field('Port de l’accès sécurisé').setValue(port)
      await vi.advanceTimersByTimeAsync(500)
    }
    await type('944')
    expect(secure().text()).toContain('Ce port est libre')
    await type('9443')
    expect(secure().text()).toContain('Ce port est déjà pris sur la machine.')
    expect(field('Port de l’accès sécurisé').element.value).toBe('9443')
    await click('Prendre le port 9444, qui est libre')
    await vi.advanceTimersByTimeAsync(500)
    expect(field('Port de l’accès sécurisé').element.value).toBe('9444')
    expect(secure().text()).toContain('Ce port est libre')
    expect(secure().text()).not.toContain('déjà pris')
    await type('8443')
    expect(checked).toEqual([944, 9443, 9444])
    expect(secure().text()).not.toContain('Ce port est libre')
  } finally {
    vi.useRealTimers()
  }
})

test('what the box answers is told, with the rule to set when it has to be', async () => {
  const internet = { public_address: '203.0.113.1', public_port: 443, local_address: '192.0.2.7', local_port: 8443 }
  service.https = { address: 'https://home.example.org', expires: 4_000_000_000, failures: [], internet }
  const secureNow = { ...filledIn, reach: 'internet', public_port: 443 } as const
  service.settings = { http_port: 8080, has_password: true, secure: secureNow }
  await open('/parametres')
  for (const [state, said, isByHand] of [
    ['waiting', 'une fois l’accès sécurisé prêt', false],
    ['asking', 'demande à la box d’ouvrir le port 443', false],
    ['set', 'homebeat a ouvert le port 443 sur la box', false],
    ['already_there', 'mène déjà le port 443 à homebeat', false],
    ['taken', 'le port 443 est déjà pris par une autre règle', false],
    ['refused', 'La box refuse d’ouvrir le port 443', true],
    ['no_answer', 'La box ne laisse pas homebeat ouvrir ses ports', true],
    ['no_public_address', 'pas d’adresse publique à elle', true],
  ] as const) {
    service.rule = { state, detail: state === 'refused' ? 'UPnP: 606' : null }
    tellChange()
    await flushPromises()
    expect(secure().text()).toContain(said)
    expect(secure().text().includes('menez le port 443 (TCP) au port 8443')).toBe(isByHand)
    expect(secure().text().includes('UPnP: 606')).toBe(state === 'refused')
  }
  await field('Port de l’accès sécurisé').setValue('9443')
  expect(secure().text()).toContain('devra mener le port 443 au port 9443')
  service.rule = { state: 'set' }
  tellChange()
  await flushPromises()
  expect(secure().text()).not.toContain('devra mener')
  await pick('De la maison seulement')
  expect(secure().text()).toContain('une heure à suivre')
  expect(secure().text()).not.toContain('Retirez aussi de la box')

  service.rule = { state: 'not_removed', public_port: 443 }
  service.https = undefined
  tellChange()
  await flushPromises()
  expect(secure().text()).toContain('n’a pas pu refermer le port 443 de la box')
})

test('what is looked up at deSEC is not for another service', async () => {
  let answer = (_: [number, unknown]) => {}
  service.domains = () => new Promise((resolve) => (answer = resolve))
  await open('/parametres')
  for (const late of [[422, [{ field: 'token', reason: 'unknown' }]], [200, ['example.org']]] as const) {
    await pick('deSEC')
    await typeToken(`s3cret-${late[0]}`)
    await pick('DuckDNS')
    answer([...late])
    await flushPromises()
    expect(secure().text()).not.toContain('deSEC ne connaît pas ce jeton')
    await pick('deSEC')
    expect(field(NAME).element.value).toBe('')
    await pick('DuckDNS')
  }
  service.domains = () => [200, ['example.org']]
  await typeToken('typed-first')
  await pick('deSEC')
  expect(service.tokens.at(-1)).toBe('typed-first')
  expect(typedIn()).toEqual(['example.org', 'homebeat.example.org'])
  await pick('DuckDNS')
  expect(field(ALIAS).element.value).toBe('')
})

test('a token is looked up again once deSEC answers', async () => {
  service.domains = () => [502, null]
  await open('/parametres')
  await typeToken('s3cret')
  service.domains = () => [200, ['example.org']]
  await field(DOMAIN).trigger('focus')
  await flushPromises()
  expect(service.tokens).toEqual(['s3cret', 's3cret'])
  expect(typedIn()).toEqual(['example.org', 'homebeat.example.org'])
})

test('what one token gave goes with it', async () => {
  const several: Record<string, string[]> = { c: ['c.example', 'd.example'], none: [] }
  service.domains = (token) => [200, several[token!] ?? [`${token}.example`]]
  await open('/parametres')
  await typeToken('a')
  await typeToken('b')
  expect(typedIn()).toEqual(['b.example', 'homebeat.b.example'])
  for (const without of ['c', 'none']) {
    await typeToken('b')
    await typeToken(without)
    expect(typedIn()).toEqual(['', ''])
  }
  await typeToken('b')
  for (const refusal of [[422, [{ field: 'password', reason: 'missing' }]], [500, null]] as const) {
    service.answer = () => [...refusal]
    await click('Activer')
    await typeToken('a')
    expect(typedIn()).toEqual(['a.example', 'homebeat.a.example'])
    await typeToken('b')
    expect(typedIn()).toEqual(['b.example', 'homebeat.b.example'])
  }
  const saved = { ...filledIn, name: 'homebeat.b.example', zone: 'b.example' }
  service.settings = { http_port: 8080, has_password: false, secure: saved }
  service.answer = () => [200, service.settings]
  await click('Activer')
  await typeToken('a')
  expect(typedIn()).toEqual(['b.example', 'homebeat.b.example'])
  await pick('DuckDNS')
  await pick('deSEC')
  expect(typedIn()).toEqual(['b.example', 'homebeat.b.example'])
})

test('a lookup cut short by a save that is refused starts again', async () => {
  service.domains = (token) => (token === 'b' ? new Promise(() => {}) : [200, ['a.example']])
  await open('/parametres')
  await typeToken('a')
  await typeToken('b')
  service.domains = () => [200, ['b.example']]
  service.answer = () => [422, [{ field: 'password', reason: 'missing' }]]
  await click('Activer')
  expect(service.tokens).toEqual(['a', 'b', 'b'])
  expect(typedIn()).toEqual(['b.example', 'homebeat.b.example'])
  await click('Activer')
  expect(service.tokens.length).toBe(3)
})

test('only the alias is typed for DuckDNS', async () => {
  await open('/parametres')
  await pick('DuckDNS')
  expect(app.findAll('label').map((label) => label.text())).not.toContain(NAME)
  expect(secure().text()).toContain('.duckdns.org')
  service.answer = () => [422, [{ field: 'name', reason: 'not_duckdns' }]]
  await field(ALIAS).setValue('ma.maison')
  await click('Activer')
  expect(secure().text()).toContain('Un alias n’a que des lettres')
  await field(ALIAS).setValue('')
  await click('Activer')
  expect(service.asked.map(([, body]) => (body as { name: string }).name)).toEqual(['ma.maison.duckdns.org', ''])

  await field(ALIAS).setValue(' Maison.duckdns.org ')
  expect(field(ALIAS).element.value).toBe('maison')
  const saved = { ...filledIn, dns: 'duckdns', name: 'maison.duckdns.org', zone: null } as const
  service.settings = { http_port: 8080, has_password: false, secure: saved }
  service.answer = () => [200, service.settings]
  await click('Activer')
  expect(service.asked.at(-1)![1]).toMatchObject({ name: 'maison.duckdns.org', zone: null })
  expect(field(ALIAS).element.value).toBe('maison')
  expect(secure().text()).not.toContain('L’adresse va changer')
  await field(ALIAS).setValue('autre')
  expect(secure().text()).toContain('L’adresse va changer')
})

const working = { address: 'https://home.example.org:8443', expires: 4_000_000_000, failures: [] }
const isFolded = () => secure().get<HTMLElement>('#secure-access-form').element.style.display === 'none'

test('the form gives way to a summary once the secure access works', async () => {
  service.settings = { http_port: 8080, has_password: false, secure: filledIn }
  service.https = { address: null, expires: null, failures: [] }
  await open('/parametres')
  expect(isFolded()).toBe(false)
  service.https = working
  tellChange()
  await flushPromises()
  expect(isFolded()).toBe(true)
  expect(secure().text()).toContain('deSEC · home.example.org · de la maison seulement')

  const saveSecure = async () => {
    await secure().get('form').trigger('submit')
    await flushPromises()
  }
  await click('Modifier')
  expect(isFolded()).toBe(false)
  await click('Replier')
  expect(isFolded()).toBe(true)
  await click('Modifier')
  service.answer = () => [422, [{ field: 'port', reason: 'taken' }]]
  await saveSecure()
  expect(isFolded()).toBe(false)
  service.answer = () => [500, null]
  await saveSecure()
  expect(isFolded()).toBe(false)
  service.answer = () => [200, service.settings]
  await saveSecure()
  expect(isFolded()).toBe(true)

  service.https = { ...working, failures: [{ step: 'address', message: 'no', retry: 4_000_000_000 }] }
  tellChange()
  await flushPromises()
  expect(isFolded()).toBe(false)
})

test('the form stays open while it is being changed', async () => {
  service.settings = { http_port: 8080, has_password: false, secure: filledIn }
  service.https = { address: null, expires: null, failures: [] }
  await open('/parametres')
  for (const [label, typed] of [['Nom de homebeat', 'other.example.org'], ['Jeton', 's3cret']] as const) {
    const before = field(label).element.value
    await field(label).setValue(typed)
    service.https = working
    tellChange()
    await flushPromises()
    expect(isFolded()).toBe(false)
    await field(label).setValue(before)
    service.https = { address: null, expires: null, failures: [] }
    tellChange()
    await flushPromises()
  }
  service.https = working
  tellChange()
  await flushPromises()
  expect(isFolded()).toBe(true)
})

const shownPublicCode = () => app.find('[aria-label="QR code de l’adresse externe"]')

test('an address from outside takes the place of the secure one in the code', async () => {
  service.settings = { http_port: 8080, has_password: false, secure: filledIn }
  service.https = working
  await open('/parametres')
  expect(shownCode().exists()).toBe(true)
  expect(shownPublicCode().exists()).toBe(false)

  const external = () => card('Adresse externe')
  const save = async () => {
    await external().get('form').trigger('submit')
    await flushPromises()
  }
  service.answer = () => [422, [{ field: 'public_url', reason: 'invalid' }, { field: 'password', reason: 'missing' }]]
  await external().get('input').setValue('http://a.b')
  await save()
  expect(external().text()).toContain('Donnez une adresse en https')
  expect(external().text()).toContain('Donnez un mot de passe')

  const public_url = 'https://home.example.net'
  service.settings = { ...service.settings, has_password: true, public_url }
  service.answer = () => [200, service.settings]
  await external().get('input').setValue('home.example.net')
  await external().get('input[type=password]').setValue('correct horse battery')
  await save()
  expect(service.asked.at(-1)).toEqual([
    'PUT /api/settings/public-url',
    { url: 'home.example.net', password: 'correct horse battery' },
  ])
  expect(external().get('input').element.value).toBe(public_url)
  expect(external().find('input[type=password]').exists()).toBe(false)
  expect(external().get('a').attributes('href')).toBe(public_url)
  const { size } = encode(public_url, { ecc: 'M', border: 4 })
  expect(shownPublicCode().attributes('viewBox')).toBe(`0 0 ${size} ${size}`)
  expect(shownCode().exists()).toBe(false)
  expect(secure().get('a').attributes('href')).toBe(working.address)

  service.settings = { ...service.settings, public_url: null }
  await click('Retirer')
  expect(service.asked.at(-1)![0]).toBe('DELETE /api/settings/public-url')
  expect(external().get('input').element.value).toBe('')
  expect(shownCode().exists()).toBe(true)
})
