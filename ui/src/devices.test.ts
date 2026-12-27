import { expect, test } from 'vitest'

import type { Device } from './api/generated'
import { sections } from './devices'

test('sorts the devices by section, and leaves the empty ones out', () => {
  const device = (name: string, category: Device['category']) => ({ name, category }) as Device
  const shown = sections([device('NAS', 'other'), device('b', 'plug'), device('a', 'plug')])
  expect(shown.map(({ title, devices }) => [title, devices.map(({ name }) => name)])).toEqual([
    ['Prises', ['a', 'b']],
    ['Autres appareils', ['NAS']],
  ])
})
