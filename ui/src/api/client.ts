import createClient from 'openapi-fetch'

import type { components, paths } from './schema'

export type Status = components['schemas']['Status']

export const api = createClient<paths>({ baseUrl: window.location.origin })
