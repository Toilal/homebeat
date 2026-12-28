<script setup lang="ts">
import { computed } from 'vue'

import type { Internet, Rule, RuleState } from '../api/generated'

const props = defineProps<{ internet: Internet; rule?: Rule | null }>()

const port = computed(() => props.internet.public_port)
const said = computed<Partial<Record<RuleState, string>>>(() => ({
  waiting: `homebeat demandera à la box d’ouvrir le port ${port.value} une fois l’accès sécurisé prêt.`,
  asking: `homebeat demande à la box d’ouvrir le port ${port.value}…`,
  set: `homebeat a ouvert le port ${port.value} sur la box, et garde cette règle à jour. Seul un essai depuis le réseau mobile dit si l’adresse s’ouvre.`,
  already_there: `Une règle de la box mène déjà le port ${port.value} à homebeat, qui n’y touchera pas.`,
  taken: `Sur la box, le port ${port.value} est déjà pris par une autre règle. Choisissez plus bas un autre port ouvert sur la box.`,
  refused: `La box refuse d’ouvrir le port ${port.value}.`,
  no_answer: 'La box ne laisse pas homebeat ouvrir ses ports : l’option UPnP y est peut-être désactivée.',
  no_public_address:
    'La box n’a pas d’adresse publique à elle : son fournisseur la partage sans doute entre plusieurs foyers. Demandez-lui une adresse IPv4 dédiée.',
}))
const isByHand = computed(
  () =>
    !props.rule || ['refused', 'no_answer', 'no_public_address'].includes(props.rule.state),
)
</script>

<template>
  <p v-if="rule && said[rule.state]" class="mt-2" role="status">{{ said[rule.state] }}</p>
  <p v-if="rule?.detail" class="text-body-medium">
    Détail technique : <span lang="en">{{ rule.detail }}</span>
  </p>
  <p v-if="isByHand" class="mt-2">
    Sur la box, menez le port {{ port }} (TCP) au port {{ internet.local_port }} de
    {{ internet.local_address ?? 'cette machine' }}, et réservez-lui cette adresse locale. Chez
    certains fournisseurs, seuls certains ports peuvent être ouverts.
  </p>
</template>
