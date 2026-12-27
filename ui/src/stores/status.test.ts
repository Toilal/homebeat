import { createPinia, setActivePinia } from 'pinia'
import { beforeEach, expect, test, vi } from 'vitest'

import { api } from '../api/client'
import { useStatusStore } from './status'

beforeEach(() => {
  vi.restoreAllMocks()
  setActivePinia(createPinia())
})

test('keeps the status of the service', async () => {
  const data = { version: '1.2.3', uptime_seconds: 4 }
  vi.spyOn(api, 'GET').mockResolvedValue({ data, response: new Response() })
  const store = useStatusStore()
  await store.load()
  expect(store.status).toEqual(data)
  expect(store.unreachable).toBe(false)
})

test('tells when the service does not answer', async () => {
  vi.spyOn(api, 'GET').mockRejectedValue(new TypeError('network'))
  const store = useStatusStore()
  await store.load()
  expect(store.unreachable).toBe(true)
})
