import { createVuetify } from 'vuetify'
import { aliases, mdi } from 'vuetify/iconsets/mdi-svg'
import 'vuetify/styles'

import './style.css'
import { savedTheme } from './theme'

const field = { variant: 'outlined', density: 'comfortable', rounded: 'lg', color: 'primary' }

export const newVuetify = () =>
  createVuetify({
    icons: { defaultSet: 'mdi', aliases, sets: { mdi } },
    defaults: {
      VTextField: field,
      VTextarea: field,
      VSelect: field,
      VAutocomplete: field,
      VCombobox: field,
    },
    theme: {
      defaultTheme: savedTheme(),
      themes: {
        light: { colors: { background: '#f3f6f6', surface: '#ffffff', primary: '#00696d' } },
        dark: { colors: { background: '#0f1414', surface: '#1a2121', primary: '#4fd8de' } },
      },
    },
  })
