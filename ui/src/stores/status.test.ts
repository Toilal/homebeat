import { createPinia, setActivePinia } from 'pinia'
import { afterEach, beforeEach, expect, test, vi } from 'vitest'

import { useStatusStore } from './status'

beforeEach(() => setActivePinia(createPinia()))
afterEach(() => vi.unstubAllGlobals())

test('keeps the status of the service', async () => {
  const data = { version: '1.2.3', uptime_seconds: 4, discovery: 'running' }
  vi.stubGlobal('fetch', async () => Response.json(data))
  const store = useStatusStore()
  await store.load()
  expect(store.status).toEqual(data)
  expect(store.unreachable).toBe(false)
})

test('tells when the service does not answer', async () => {
  vi.stubGlobal('fetch', async () => {
    throw new TypeError('network')
  })
  const store = useStatusStore()
  await store.load()
  expect(store.unreachable).toBe(true)
})

test('tells when the service answers an error', async () => {
  vi.stubGlobal('fetch', async () => new Response('', { status: 500 }))
  const store = useStatusStore()
  await store.load()
  expect(store.unreachable).toBe(true)
})
