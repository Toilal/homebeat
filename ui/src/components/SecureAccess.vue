<script setup lang="ts">
import type { Https, Step } from "../api/generated";
import { dateTime } from "../dates";

defineProps<{ https?: Https | null }>();

const FAILURES: Record<Step, string> = {
  address: "Le nom n’a pas pu être associé à cette machine.",
  certificate: "Le certificat n’a pas pu être obtenu.",
  listen: "Le port ne peut pas être ouvert.",
};
</script>

<template>
  <v-card border flat>
    <v-card-text class="any-wrap">
      <h2 class="text-title-medium mb-2">Accès sécurisé</h2>
      <p v-if="!https">
        Non configuré. La section <code>[https]</code> du fichier de
        configuration donne à homebeat une adresse sécurisée.
      </p>
      <template v-else>
        <p v-if="https.address">
          <a :href="https.address" class="text-primary">{{ https.address }}</a>
        </p>
        <p v-else-if="!https.expires && !https.failures.length">
          Certificat en cours d’obtention…
        </p>
        <p v-if="https.expires" class="text-medium-emphasis">
          {{
            https.address
              ? "Certificat valable jusqu’au"
              : "Certificat expiré le"
          }}
          {{ dateTime(https.expires) }}.
        </p>
        <v-alert
          v-for="failure in https.failures"
          :key="failure.step"
          type="error"
          variant="tonal"
          class="mt-4"
        >
          <p>{{ FAILURES[failure.step] }}</p>
          <p class="text-body-medium">
            Détail technique : <span lang="en">{{ failure.message }}</span>
          </p>
          <p class="text-body-medium">
            Nouvel essai le {{ dateTime(failure.retry) }}.
          </p>
        </v-alert>
      </template>
    </v-card-text>
  </v-card>
</template>
