import { afterEach, beforeEach, expect, test, vi } from 'vitest'

import page from '../index.html?raw'
import { saveTheme } from './theme'
import { newVuetify } from './vuetify'

let systemIsDark: boolean
beforeEach(() => {
  systemIsDark = false
  vi.stubGlobal('matchMedia', () => ({ matches: systemIsDark, addEventListener() {} }))
})
afterEach(() => {
  localStorage.clear()
  vi.unstubAllGlobals()
})

/** What the browser paints the page with until the application starts. */
function startOf(name: 'color-scheme' | 'theme-color') {
  document.head.innerHTML = /<head>(.*)<\/head>/s.exec(page)![1]!
  new Function(document.querySelector('script')!.textContent)()
  return document.querySelector<HTMLMetaElement>(`meta[name=${name}]`)!.content
}
const schemeAtStart = () => startOf('color-scheme')

test.each(['light', 'dark'] as const)('the page starts in the %s theme picked', (theme) => {
  saveTheme(theme)
  expect(schemeAtStart()).toBe(theme)
})

test('the page starts as the system by default', () => {
  expect(schemeAtStart()).toBe('light dark')
  saveTheme('system')
  expect(schemeAtStart()).toBe('light dark')
})

test.each([
  ['system', false, 'light'],
  ['system', true, 'dark'],
  ['light', true, 'light'],
  ['dark', false, 'dark'],
] as const)('with the theme %s, dark system: %s, the bar of the phone starts %s', (theme, dark, bar) => {
  systemIsDark = dark
  saveTheme(theme)
  const { themes } = newVuetify().theme
  expect(startOf('theme-color')).toBe(themes.value[bar]!.colors.surface)
})
