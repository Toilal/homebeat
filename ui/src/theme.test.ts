import { afterEach, expect, test } from 'vitest'

import page from '../index.html?raw'
import { saveTheme } from './theme'

afterEach(() => localStorage.clear())

/** What the browser paints the page with until the application starts. */
function schemeAtStart() {
  document.head.innerHTML = /<head>(.*)<\/head>/s.exec(page)![1]!
  new Function(document.querySelector('script')!.textContent)()
  return document.querySelector<HTMLMetaElement>('meta[name=color-scheme]')!.content
}

test.each(['light', 'dark'] as const)('the page starts in the %s theme picked', (theme) => {
  saveTheme(theme)
  expect(schemeAtStart()).toBe(theme)
})

test('the page starts as the system by default', () => {
  expect(schemeAtStart()).toBe('light dark')
  saveTheme('system')
  expect(schemeAtStart()).toBe('light dark')
})
