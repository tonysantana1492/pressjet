{{- define "pressjet.name" -}}
{{- default .Chart.Name .Values.nameOverride | trunc 63 | trimSuffix "-" }}
{{- end }}

{{- define "pressjet.fullname" -}}
{{- if .Values.fullnameOverride }}
{{- .Values.fullnameOverride | trunc 63 | trimSuffix "-" }}
{{- else }}
{{- $name := default .Chart.Name .Values.nameOverride }}
{{- if contains $name .Release.Name }}
{{- .Release.Name | trunc 63 | trimSuffix "-" }}
{{- else }}
{{- printf "%s-%s" .Release.Name $name | trunc 63 | trimSuffix "-" }}
{{- end }}
{{- end }}
{{- end }}

{{- define "pressjet.selectorLabels" -}}
app.kubernetes.io/name: {{ include "pressjet.name" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
{{- end }}

{{- define "pressjet.labels" -}}
helm.sh/chart: {{ printf "%s-%s" .Chart.Name .Chart.Version | replace "+" "_" | trunc 63 | trimSuffix "-" }}
{{ include "pressjet.selectorLabels" . }}
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
{{- end }}

{{- define "pressjet.serviceAccountName" -}}
{{- if .Values.serviceAccount.create }}
{{- default (include "pressjet.fullname" .) .Values.serviceAccount.name }}
{{- else }}
{{- default "default" .Values.serviceAccount.name }}
{{- end }}
{{- end }}

{{/* An image reference: repository@digest, or repository:tag with the appVersion by default. */}}
{{- define "pressjet.image" -}}
{{- $image := index . 0 }}
{{- $root := index . 1 }}
{{- if $image.digest }}
{{- printf "%s@%s" $image.repository $image.digest }}
{{- else }}
{{- printf "%s:%s" $image.repository (default $root.Chart.AppVersion $image.tag) }}
{{- end }}
{{- end }}

{{- define "pressjet.secretName" -}}
{{- printf "%s-secrets" (include "pressjet.fullname" .) }}
{{- end }}

{{/*
The Secret and key a secret setting comes from, as "name key", or "" when it is not set.
Arguments: root, the setting ({existingSecret, key, value|content}), the field holding an inline
value, and the key the chart-created Secret stores it under.
*/}}
{{- define "pressjet.secretSource" -}}
{{- $root := index . 0 }}
{{- $setting := index . 1 }}
{{- $field := index . 2 }}
{{- $key := index . 3 }}
{{- if $setting.existingSecret }}
{{- printf "%s %s" $setting.existingSecret (default $key $setting.key) }}
{{- else if (index $setting $field) }}
{{- printf "%s %s" (include "pressjet.secretName" $root) $key }}
{{- end }}
{{- end }}

{{/* An env entry from a secret setting, or nothing when it is not set. */}}
{{- define "pressjet.secretEnv" -}}
{{- $name := index . 0 }}
{{- $source := include "pressjet.secretSource" (rest .) }}
{{- if $source }}
{{- $parts := splitList " " $source }}
- name: {{ $name }}
  valueFrom:
    secretKeyRef:
      name: {{ index $parts 0 }}
      key: {{ index $parts 1 }}
{{- end }}
{{- end }}

{{/* The variables the config map may not set, and the section that sets each instead. */}}
{{- define "pressjet.reservedVariables" -}}
PRESSJET_API_KEY: auth.apiKey
PRESSJET_API_KEYS_FILE: auth.keysFile
PRESSJET_AUTH: auth.disabled
PRESSJET_PORT: the chart (the container listens on 8080)
PRESSJET_METRICS_TOKEN: metrics.token
PRESSJET_SIGNING_P12_BASE64: signing.certificate
PRESSJET_SIGNING_P12_PASSPHRASE: signing.certificate
PRESSJET_TSA_URL: signing.tsa.url
PRESSJET_TSA_AUTHORIZATION: signing.tsa.authorization
PRESSJET_VERIFICATION_KEY: signing.verificationKey
PRESSJET_TICKET_KEYS: tickets.keys
PRESSJET_SIGNING_KEYS: signing.envelopeKeys
PRESSJET_SIGNING_KEYS_FILE: signing.envelopeKeys
PRESSJET_SIGNING_PROXY_SECRET: extraEnv (from a Secret)
PRESSJET_TRUST_ANCHORS: signing.trustAnchors
PRESSJET_TEMPLATE_DIR: templates
PRESSJET_FONTS_DIR: fonts
PRESSJET_HTML_SOCKET: htmlReference
PRESSJET_JOBS_DATABASE_URL: jobs
PRESSJET_JOBS_WEBHOOKS_FILE: jobs.webhooks
{{- end }}

{{/* Refuses combinations of values the server or the cluster would refuse later. */}}
{{- define "pressjet.validate" -}}
{{- $v := .Values }}
{{- $reserved := include "pressjet.reservedVariables" . | fromYaml }}
{{- range $name, $value := $v.config }}
{{- if not (hasPrefix "PRESSJET_" $name) }}
{{- fail (printf "config.%s: only PRESSJET_* variables belong in config; use extraEnv for others" $name) }}
{{- end }}
{{- if hasKey $reserved $name }}
{{- fail (printf "config.%s: set it through %s instead" $name (get $reserved $name)) }}
{{- end }}
{{- end }}
{{- $keysFile := or $v.auth.keysFile.existingSecret $v.auth.keysFile.content }}
{{- $apiKey := or $v.auth.apiKey.existingSecret $v.auth.apiKey.value }}
{{- if $v.auth.disabled }}
{{- if or $keysFile $apiKey }}
{{- fail "auth: disabled is true, so leave auth.keysFile and auth.apiKey empty" }}
{{- end }}
{{- if $v.jobs.enabled }}
{{- fail "jobs: durable jobs need API keys (auth.keysFile or auth.apiKey); each key ID is a project" }}
{{- end }}
{{- else if and $keysFile $apiKey }}
{{- fail "auth: set auth.keysFile or auth.apiKey, not both" }}
{{- else if not (or $keysFile $apiKey) }}
{{- fail "auth: set auth.keysFile (recommended) or auth.apiKey, or auth.disabled=true for a private network" }}
{{- end }}
{{- if and $v.auth.apiKey.value (lt (len $v.auth.apiKey.value) 32) }}
{{- fail "auth.apiKey.value: a key needs at least 32 characters" }}
{{- end }}
{{- $tickets := or $v.tickets.keys.existingSecret $v.tickets.keys.value }}
{{- if and $tickets $v.auth.disabled }}
{{- fail "tickets.keys: render tickets need API keys; with auth.disabled every caller may already render" }}
{{- end }}
{{- range $index, $key := splitList "," $v.tickets.keys.value }}
{{- if and $v.tickets.keys.value (ne (len (b64dec (trim $key))) 32) }}
{{- fail (printf "tickets.keys.value: key %d is not 32 bytes in base64 (pressjet keys ticket makes one)" (add1 $index)) }}
{{- end }}
{{- end }}
{{- if $v.metrics.enabled }}
{{- if not (or $v.metrics.token.existingSecret $v.metrics.token.value) }}
{{- fail "metrics: set metrics.token (existingSecret or a value of at least 32 characters)" }}
{{- end }}
{{- if and $v.metrics.token.value (lt (len $v.metrics.token.value) 32) }}
{{- fail "metrics.token.value: the token needs at least 32 characters" }}
{{- end }}
{{- end }}
{{- if and $v.signing.certificate.p12Base64 (not $v.signing.certificate.existingSecret) (not $v.signing.certificate.passphrase) }}
{{- fail "signing.certificate: give the passphrase with p12Base64" }}
{{- end }}
{{- if and $v.templates.enabled (not (or $v.templates.files $v.templates.volume)) }}
{{- fail "templates: set templates.files or templates.volume" }}
{{- end }}
{{- if and $v.templates.volume (or $v.templates.volume.configMap $v.templates.volume.secret $v.templates.volume.projected) (not $v.templates.fileNames) }}
{{- fail "templates.volume: a ConfigMap, Secret or projected volume holds symbolic links, which the server refuses; list the files in templates.fileNames" }}
{{- end }}
{{- range $v.templates.fileNames }}
{{- if not (regexMatch "^[a-z0-9][a-z0-9-]{0,63}\\.template\\.json$" .) }}
{{- fail (printf "templates.fileNames: %s: name it <id>.template.json, the id in lowercase letters, digits and hyphens" .) }}
{{- end }}
{{- end }}
{{- if and $v.templates.files $v.templates.volume }}
{{- fail "templates: set templates.files or templates.volume, not both" }}
{{- end }}
{{- if and $v.fonts.enabled (not $v.fonts.volume) }}
{{- fail "fonts: set fonts.volume" }}
{{- end }}
{{- if $v.jobs.enabled }}
{{- if not (or $v.jobs.password.existingSecret $v.jobs.password.value) }}
{{- fail "jobs.password: set existingSecret or a value (a random hexadecimal string)" }}
{{- end }}
{{- if and $v.jobs.password.value (not (regexMatch "^[A-Za-z0-9_-]+$" $v.jobs.password.value)) }}
{{- fail "jobs.password.value: use letters, digits, - and _ only (it goes into a connection string)" }}
{{- end }}
{{- if eq $v.jobs.mode "bundled" }}
{{- if or (ne (int $v.replicaCount) 1) $v.autoscaling.enabled }}
{{- fail "jobs.mode=bundled keeps the database in the pod: set replicaCount=1 and autoscaling.enabled=false, or use jobs.mode=external" }}
{{- end }}
{{- else if eq $v.jobs.mode "external" }}
{{- if not $v.jobs.external.proxy }}
{{- fail "jobs.mode=external: the server reaches PostgreSQL only over 127.0.0.1, so set jobs.external.proxy to a container listening there" }}
{{- end }}
{{- else }}
{{- fail (printf "jobs.mode: %q is neither bundled nor external" $v.jobs.mode) }}
{{- end }}
{{- end }}
{{- end }}
