<script setup lang="ts">
import type { Https, Rule, Settings, Step } from "../api/generated";
import { dateTime } from "../dates";
import BoxRule from "./BoxRule.vue";
import QrCode from "./QrCode.vue";
import SecureForm from "./SecureForm.vue";

defineProps<{
  https?: Https | null;
  rule?: Rule | null;
  settings?: Settings;
}>();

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
        Désactivé. Il donne à homebeat une adresse en <code>https</code>, que
        les téléphones demandent pour installer l’application.
      </p>
      <template v-else>
        <template v-if="https.address">
          <p>
            <a :href="https.address" class="text-primary">{{ https.address }}</a>
          </p>
          <QrCode
            :text="https.address"
            label="QR code de l’adresse sécurisée"
            class="qr d-block my-2"
          />
          <p class="mb-4">
            {{
              https.internet
                ? "Scannez ce code avec un téléphone pour y ouvrir homebeat."
                : "Scannez ce code avec un téléphone connecté au réseau de la maison pour y ouvrir homebeat."
            }}
          </p>
        </template>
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
        <div v-if="https.internet" class="mt-4">
          <p v-if="https.internet.public_address">
            Le nom mène à l’adresse publique
            {{ https.internet.public_address }}.
          </p>
          <p
            v-else-if="!https.failures.some(({ step }) => step === 'address')"
          >
            Recherche de l’adresse publique de la box…
          </p>
          <BoxRule :internet="https.internet" :rule />
        </div>
        <v-alert
          v-for="failure in https.failures"
          :key="failure.step"
          type="error"
          variant="tonal"
          class="mt-4"
        >
          <p>
            {{
              https.internet && failure.step === "address"
                ? "Le nom n’a pas pu être associé à l’adresse publique de la box."
                : FAILURES[failure.step]
            }}
          </p>
          <p class="text-body-medium">
            Détail technique : <span lang="en">{{ failure.message }}</span>
          </p>
          <p class="text-body-medium">
            Nouvel essai le {{ dateTime(failure.retry) }}.
          </p>
        </v-alert>
      </template>
      <v-alert
        v-if="rule?.state === 'not_removed'"
        type="warning"
        variant="tonal"
        class="mt-4"
      >
        homebeat n’a pas pu refermer le port {{ rule.public_port }} de la box. Il
        réessaie toutes les 5 minutes ; vous pouvez aussi retirer la règle vous-même
        sur la box.
      </v-alert>
      <SecureForm v-if="settings" :settings class="mt-6" />
    </v-card-text>
  </v-card>
</template>

<style scoped>
.qr {
  width: 200px;
  max-width: 100%;
}
</style>
