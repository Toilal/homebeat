import { flushPromises, mount } from '@vue/test-utils'
import { createPinia } from 'pinia'
import { afterEach, beforeEach, expect, test, vi } from 'vitest'

import type { Device, Discovery } from './api/generated'
import App from './App.vue'
import { router } from './router'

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

let service: { added: Device[]; discovered: Device[]; discovery: Discovery; broken: boolean }
let tellChange: () => void
let app: ReturnType<typeof mount>

beforeEach(() => {
  service = { added: [], discovered: [], discovery: 'running', broken: false }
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
      const { discovery } = service
      return Response.json({ version: '1', uptime_seconds: 1, discovery })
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
  app = mount(App, { global: { plugins: [createPinia(), router] } })
  await flushPromises()
}

async function click(label: string) {
  const button = app.findAll('button').find((button) => button.text() === label)
  await button!.trigger('click')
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
