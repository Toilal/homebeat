import {
  mdiDevices,
  mdiKodi,
  mdiLightbulbGroup,
  mdiNas,
  mdiPowerSocketFr,
} from '@mdi/js'

import { dateTime } from './dates'
import type { Category, Device, Kind } from './api/generated'

export const SECTIONS: { category: Category; title: string }[] = [
  { category: 'plug', title: 'Prises' },
  { category: 'light', title: 'Éclairages' },
  { category: 'other', title: 'Autres appareils' },
]

export const ICONS: Record<Kind, string> = {
  shelly_plug: mdiPowerSocketFr,
  hue_bridge: mdiLightbulbGroup,
  file_server: mdiNas,
  kodi: mdiKodi,
  unknown: mdiDevices,
}

/** The sections that hold a device, in their order. */
export function sections(devices: Device[]) {
  return SECTIONS.map((section) => ({
    ...section,
    devices: devices
      .filter((device) => device.category === section.category)
      .sort((a, b) => a.name.localeCompare(b.name, 'fr')),
  })).filter((section) => section.devices.length > 0)
}

export function lastSeen(device: Device) {
  return dateTime(device.last_seen)
}
