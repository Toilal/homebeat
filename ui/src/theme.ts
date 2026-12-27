const KEY = 'theme'

/** `system` is Vuetify's name for the theme that follows the system. */
export const THEMES = [
  { value: 'system', title: 'Par défaut' },
  { value: 'light', title: 'Clair' },
  { value: 'dark', title: 'Sombre' },
] as const

export type Theme = (typeof THEMES)[number]['value']

export function savedTheme(): Theme {
  try {
    const saved = localStorage.getItem(KEY)
    return THEMES.find(({ value }) => value === saved)?.value ?? 'system'
  } catch {
    // The browser may refuse to keep anything.
    return 'system'
  }
}

export function saveTheme(theme: Theme) {
  try {
    localStorage.setItem(KEY, theme)
  } catch {
    // The theme then holds until the page is closed.
  }
}

/** The bar of the phone goes on from that of the application. */
export function colourPhoneBar(colour: string) {
  document.querySelector<HTMLMetaElement>('meta[name=theme-color]')?.setAttribute('content', colour)
}

/** Tells when another tab saves a theme, until the function returned is called. */
export function onThemeSaved(changed: () => void) {
  window.addEventListener('storage', changed)
  return () => window.removeEventListener('storage', changed)
}
