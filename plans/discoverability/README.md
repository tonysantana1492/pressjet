# Auditoría y plan: que una IA (y una persona) encuentre todo lo que PressJet hace

Fecha: 2026-12-06. Base auditada: `origin/main` en `e0a3139` (655 commits por delante del
checkout local `bench/jspdf`), el sitio en vivo `pressjet.dev`, el "About" de GitHub y los
registros npm, PyPI y crates.io. Nada se compiló ni se ejecutó; nada se modificó.

Informes detallados (con evidencia `archivo:línea`):

| Informe | Contenido |
| --- | --- |
| [audit/engine.md](audit/engine.md) | ~300 funcionalidades del motor, HTML, PAdES, WASM y fachada Rust, con estado de documentación |
| [audit/server.md](audit/server.md) | CLI, rutas HTTP, tenancy, firma, Cloud, despliegue; checklist estilo DocuSign; adaptadores |
| [audit/sdks.md](audit/sdks.md) | Matriz de paridad de SDKs, metadatos de cada paquete, ruta de descubrimiento para agentes |
| [audit/site.md](audit/site.md) | Los 104 enlaces a GitHub del sitio, vista de crawler de cada página, visibilidad por funcionalidad |
| [audit/docs.md](audit/docs.md) | Las 68 páginas de docs una por una, comparativa, plantillas, firma, changelog, llms.txt, nombres |

## 1. Diagnóstico

El problema no es que falte documentación de referencia: casi todo está escrito en algún
sitio. El problema es **dónde** y **cómo** está escrito. Cada una de las tres respuestas
equivocadas de la IA tiene una causa concreta en el texto publicado.

**"La descripción es vaga."**

- GitHub About: "Fast PDF rendering server: describe documents with flexbox…". No dice HTML,
  plantillas, firma, WASM ni MCP. Temas: `flexbox jsx pdf pdf-generation rust sdk self-hosted`.
- Home: título, h1, meta, OG y JSON-LD describen solo un motor JSON/HTML a PDF. La firma en el
  hero son tres palabras ("Signing included").
- npm y PyPI: "SDK for Pressjet, the open PDF rendering service". `@pressjet/wasm` no tiene
  keywords ni la palabra "PDF". Los seis paquetes de plataforma no tienen README.
- Ninguna página lista lo que el producto hace. `capabilities.md` son 31 filas con nombre y
  enlaces a archivos `.rs`; `capabilities.json` no tiene campo de descripción ni URL de docs.

**"Forme es superior porque tiene plantillas."**

- `docs/comparison.md` le da a cada competidor una fila detallada y a PressJet **ninguna**. La
  única vez que aparece "template" es para decir que Forme lo tiene.
- `docs/templates.md` tiene 18 líneas y nunca dice "PressJet tiene un sistema de plantillas".
- El render por ID está bajo *Self-hosting*; el registro versionado (revisiones, activar,
  revertir) bajo *Tenancy*; la sintaxis bajo *AI agents*. Catorce ubicaciones en total.
- El sitio no tiene entrada de plantillas en la navegación ni sección en home o `/features/`.
- `llms.txt` no enlaza ninguna de las seis páginas del grupo Templates.

**"No tiene infraestructura tipo DocuSign ni adaptadores."**

- De ~45 capacidades de una plataforma de firma, el código implementa ~35. El sitio y el README
  comunican ~6.
- Todo vive en una sola página, `docs/cloud.md` (975 líneas), titulada "PressJet Cloud
  **development** API", enlazada desde dos sitios, ausente de README, home de docs, comparativa,
  catálogo, changelog, llms.txt y de todo el sitio web.
- La palabra **"pilot"** aparece 12 veces en `signing.md`, 6-7 en otras seis páginas, en el
  README, en la tarjeta del home de docs y en `/signing/` ("PressJet Sign · pilot"). Dos páginas
  llevan `badge: Pilot`. Varias dicen "compílalo desde el código" aunque la imagen Beta 9 ya lo
  ejecuta.
- Los adaptadores e integraciones (bases de datos, S3, SMTP, OIDC, Stripe, CSC, eID Easy, KMS,
  HSM, Helm, Vercel) no tienen página propia; solo encabezados dentro de dos páginas muy largas.

**Causas estructurales comunes**

- **Enlaces que sacan del sitio.** 104 enlaces a GitHub en el sitio (14 deberían ir a docs) y
  435 en docs (139 desde la matriz de capacidades). El lector sale a GitHub para: changelog,
  referencia de SDKs, OpenAPI, esquemas JSON, plugin de Claude, extensión de VS Code.
- **Changelog.** Los tres enlaces "Changelog" del sitio (`index.html:102`,
  `features/index.html:46`, `beta.html:81`) van a GitHub. El "Changelog" de docs es
  `release-notes.md`, 36 líneas. El `CHANGELOG.md` real (730 líneas) no está publicado, no tiene
  sección Beta 8 y no menciona Cloud ni una vez.
- **llms.txt** cubre 15 de 65 páginas de docs, no lista capacidades y abre con una discrepancia
  de versiones. No hay `llms-full.txt` ni espejos `.md`.
- **Tono defensivo.** ~40 de 68 páginas abren con una instrucción o un descargo, no con lo que
  la funcionalidad hace. La página "Documentation audit" está en la navegación pública con una
  lista de "Remaining gaps".
- **Datos obsoletos.** README, llms.txt, release notes y varias guías dicen "npm en Beta 7,
  crates.io en Beta 8"; ambos están en Beta 9. La corrección existe en `docs/beta9-registries`,
  sin fusionar y sin PR. `/digital-signatures/` anuncia solo PAdES B-B; `/features/` dice
  "PDF/A-2b, PDF/UA-1" y "PKCS#12 only".
- **Nombres.** "PressJet" (106) y "Pressjet" (167) conviven. El servicio de firma tiene doce
  nombres; "template" tiene quince usos; `/v1/signing/*` nombra dos APIs distintas.

## 2. Inventario de funcionalidades y visibilidad

Estado: **V** visible y claro · **D** documentado pero escondido o con tono que lo niega ·
**R** solo en referencia o de pasada · **N** no aparece en docs ni sitio. El detalle fila por
fila está en los informes.

### Generación de documentos

| Funcionalidad | Estado | Dónde está hoy / qué falta |
| --- | --- | --- |
| Documento JSON nativo, Flexbox, paginación | V | — |
| HTML y CSS de impresión (compilador nativo) | V | Falta lista de elementos soportados |
| CSS Grid (solo vía HTML), `var()`, `rowspan`, `object-fit`, `<tfoot>`, `<caption>`, `<colgroup>` | R/N | `html.md` lista `colspan` solo; el resto sin mencionar |
| Tabla nativa (`table`, `tableColumns`), cabeceras repetidas | R | Solo en referencia de formato |
| Cabeceras/pies, contadores de página, saltos, viudas/huérfanas | D | `guides/pagination.md` no dice qué se soporta |
| Tipografía: shaping OpenType, bidi/RTL, árabe | D | `document-format.md` aún dice "Latin, Greek and Cyrillic" |
| Partición de palabras por idioma, `textWrap: pretty/balance` | R | Idiomas sin listar; la auditoría pública dice que no existe |
| Fuentes propias, fallback, subsetting | V | Formatos y cadena de fallback sin listar |
| Imágenes: JPEG directo, PNG con alfa, perfiles ICC, WebP | N | Sin mención |
| SVG vectorial | R | Sin tarjeta en `/features/` |
| Degradados, sombras, opacidad | R | Solo en referencia |
| Códigos de barras (QR, PDF417, Data Matrix, Code 128) | D | Mitad de `verification.md`; sin página propia |
| Gráficos (barras, línea, área, tarta, donut, dispersión) | D | Buena guía; fuera de catálogo, llms.txt y `/features/` |
| Marcadores desde encabezados, hipervínculos, destinos con nombre | R | Una frase cada uno |
| Dibujo de página fija (`/v1/draw`, flow) | R | Sin guía; esquema fuera de llms.txt |

### Plantillas

| Funcionalidad | Estado | Dónde está hoy / qué falta |
| --- | --- | --- |
| Plantilla + datos (`field`, `each`) | D | Sintaxis dentro de un prompt en `agents/templates.md` |
| CLI `template check` / `render`, `pressjet dev` con datos | D | `pressjet dev` solo en página fuera de navegación |
| Render por ID `POST /v1/templates/{id}/render` | D | Bajo *Self-hosting*; fuera de la tabla de `http-api.md` |
| Registro versionado: revisiones, validar, activar, revertir, vista previa | D | Bajo *Tenancy*; nunca llamado "registro de plantillas" |
| Render asíncrono y por lotes de una plantilla | D | Bajo página "pilot" |
| `renderTemplate` en los cuatro SDK HTTP | N | En ningún README ni en el sitio |
| Tres plantillas incluidas en el paquete npm | R | Un párrafo; fuera de la galería |
| Constructor visual de plantillas | D | Página sin texto, solo en el pie del sitio |
| Enlace de gráficos y códigos de barras a datos | R/N | Tres lugares; gráficos sin documentar |
| Plantillas de sobre (firma) y de espacio de trabajo | D | Solo `cloud.md` |
| Lo que **no** hay: condicionales en la gramática v1, expresiones, parciales, tablas en la gramática | N | Hay que decirlo explícitamente |

### Operaciones sobre PDF

| Funcionalidad | Estado | Dónde está hoy / qué falta |
| --- | --- | --- |
| Unir PDFs (conserva etiquetas; un marcador por entrada) | V/N | El marcador por entrada no se menciona |
| Superponer sellos y marcas de agua (`/v1/overlay`) | D | Ausente de `/features/`; el enlace del home va a otra cosa |
| Rasterizar y vista previa PNG | V | Normalización de imagen única (WebP) sin mencionar |
| Reordenar, rotar, duplicar, extraer, dividir páginas | D | Presentado como herramienta de navegador; existe en motor y WASM |
| Redacción: plan, vista previa, aplicar, lote | D | CLI y Rust; ausente de `/features/` |
| AcroForm: crear, rellenar, exportar, aplanar | D | Sección de `document-format.md`; nodo `field` fuera de la tabla de nodos |
| Cifrado AES-256 y permisos | D | Los ocho permisos sin listar; ausente de `/features/` |
| PDF/A-2b, 3b, 4, 4f; PDF/UA-1 y UA-2 | D | `standards.md` abre con un descargo; `/features/` dice solo 2b y UA-1 |
| Factur-X / ZUGFeRD | D | Sección de `html.md`; sin guía de factura electrónica |
| Archivos asociados y metadatos | R | — |
| Códigos de verificación firmados por página y `/v1/verify` | V | — |
| Documentos guardados (`store: true`) | R | En ningún README de SDK |
| Informe de layout con JSON Pointer; inspección (cajas, fuentes, saltos, tiempos) | V | — |

### Firma digital (certificados)

| Funcionalidad | Estado | Dónde está hoy / qué falta |
| --- | --- | --- |
| PAdES B-B, B-T, B-LT, B-LTA; validación | D | Sitio y dos README de SDK aún dicen "B-B" |
| Sellado de tiempo RFC 3161, OCSP/CRL | D | — |
| Certificación DocMDP niveles 1-3 | D | Bajo *Self-hosting* |
| Firma visible, incluida apariencia gráfica y `location` | R/N | Apariencia gráfica y ubicación sin documentar |
| Aprobaciones secuenciales; re-firma incremental | R | — |
| Proveedores: PKCS#12, PKCS#11/HSM, AWS KMS, Azure Key Vault, Google Cloud KMS | D | Solo Rust; no están en la primera pantalla |
| Firma externa con punto de control y reanudación | N | — |

### Firma electrónica (flujos tipo DocuSign)

| Funcionalidad | Estado | Dónde está hoy / qué falta |
| --- | --- | --- |
| Sobres con ciclo de vida, firma en orden o en paralelo | D | Etiquetado "pilot" |
| Páginas de remitente y firmante incluidas, sustituibles | V | — |
| Firma con tu propia base de datos (API sin estado, 5 SDK) | D | "integrator examples" |
| Varios documentos por sobre (16), 128 destinatarios | D | Solo `cloud.md`; otras páginas dicen 2 o 32 |
| Subir un PDF y colocar campos visualmente; 11 tipos de campo | D | Solo `cloud.md` |
| Roles: firmante, aprobador, testigo, lector, copia | D | Solo `cloud.md` |
| Firma incrustada (iframe + eventos) y enlaces de panel | D | Solo `cloud.md` / `signing-pages.md` |
| Recordatorios, plazos, rechazo, revocación, reasignar, delegar | D | Solo `cloud.md` |
| Código de acceso, OTP por correo, verificación eID | D | Solo `cloud.md` |
| Webhooks firmados con registro y reintento; flujo SSE | D | Solo `cloud.md` |
| Plantillas de sobre, envío masivo CSV, formularios públicos, flujos condicionales, envío programado | D | Solo `cloud.md` |
| Certificado de finalización, cadena de auditoría, exportación SIEM, página pública de verificación, verificador offline | D | Solo `cloud.md` |
| Firma con certificado del firmante, CSC remoto, eID Easy avanzada/cualificada | D | Solo `cloud.md` |
| Equipos y roles, SSO OIDC, Google/Microsoft, MFA, claves de integración | D | Solo `cloud.md` |
| Marca, retención, retención legal, exportación/borrado de datos, informes | D | Solo `cloud.md` |
| Planes y facturación con Stripe; modo 21 CFR Part 11; copias cifradas | D | Solo `cloud.md` |

### Plataforma, SDK y agentes

| Funcionalidad | Estado | Dónde está hoy / qué falta |
| --- | --- | --- |
| CLI (≈30 subcomandos) | R | Repartidos en ~15 páginas; no hay referencia de CLI |
| SDK TypeScript (JSX, render local), Python (sync/async), Go, PHP | D | Toda la referencia está en README de GitHub |
| SDK Rust en proceso | D | Ninguna página del sitio web lo menciona |
| WASM: navegador, Node, edge; React, Preact, Vue, Svelte; adaptador react-pdf | D | `mergePdfs`, `assemblePages`, `mountPreview`, `toDocument` sin mención |
| MCP (stdio y HTTP), Agent Skill, plugin de Claude Code, instalador, Cursor, Codex | V/D | El instalador no está en docs; el skill solo enseña "escribe JSON y renderiza" |
| Extensión de VS Code | R | Solo README en GitHub |
| Trabajos durables, lotes hasta 10.000, webhooks firmados | D | `badge: Pilot`; ningún SDK tiene cliente |
| Almacén de artefactos: S3/MinIO, disco, PostgreSQL | D | Fuera del catálogo |
| Tickets de render para navegador | V | — |
| Multi-inquilino: organizaciones, proyectos, claves, cuotas, uso, API de administración | D | Abre con una variable de entorno |
| Consola local (plantillas, claves, uso) | R | Dos líneas |
| Docker, 7 Compose, Kubernetes, Helm, KEDA, Vercel, métricas Prometheus | D | Helm en una frase; nombres de métricas sin listar |
| Herramientas web: playground, constructor de plantillas, constructor de paquetes, redacción, benchmarks | D | Enlaces sueltos; sin página índice |
| Guías de migración (8) y comparativa | D | Ninguna enlazada desde el sitio |

### Lo que la auditoría confirma que **no** existe

Conviene saberlo antes de afirmar nada. No hay: adaptadores MySQL/MongoDB empaquetados (son
recetas en la documentación, verificadas en CI; SQLite es un ejemplo ejecutable), Vercel Blob,
APIs de proveedores de correo (solo SMTP), SMS, SAML, interfaz en varios idiomas, KMS/HSM para
el sello del servidor (solo PKCS#12; KMS y HSM son de la librería Rust), SDK para `/cloud/v1`,
servicio alojado (el borrador legal dice "does not exist yet"), render por HTTP de redacción.
El home dice "Signing state lives in your PostgreSQL, MySQL or MongoDB": cierto solo vía recetas.

También hay tres sobre-afirmaciones en la matriz: "AcroForm fill and flatten" para SDK HTTP y
WASM (solo crean campos), tickets para todos los SDK (solo TypeScript los canjea), y "CSS Grid"
en el README como si fuera modo del motor.

## 3. Enfoques considerados

| Enfoque | Qué es | Ventaja | Coste |
| --- | --- | --- | --- |
| A. Parches a mano | Corregir cada página, enlace y descripción donde está | Rápido | Vuelve a desviarse en la siguiente funcionalidad |
| **B. Catálogo como fuente única (recomendado)** | Ampliar `capabilities.json` con descripción, URL de guía y estado; generar de él la página de funcionalidades, `/features/`, `llms.txt`, `llms-full.txt`, la lista del README y el JSON-LD; verificar en CI | Una funcionalidad nueva aparece en todas partes o el CI falla | Una fase de herramientas antes de escribir contenido |
| C. Reescritura completa de docs | Nueva arquitectura de información desde cero | Coherencia total | Semanas; rompe URLs ya indexadas |

Recomiendo **B, con una Fase 0 de parches inmediatos** al estilo A. La referencia actual es
buena; lo que falta son páginas de entrada, afirmaciones claras y un mecanismo que impida que
el catálogo y el sitio se separen otra vez. `scripts/check-docs.py --write` ya genera la tabla
de capacidades desde el JSON, así que B extiende algo que existe.

## 4. Plan por fases

Cada fase es una rama desde `main` y un PR. Los nombres de archivo se refieren a `main`.

### Fase 0 · Correcciones inmediatas (un PR, sin contenido nuevo)

1. Fusionar `docs/beta9-registries` (npm y crates.io ya están en Beta 9) y actualizar
   `capabilities.json` `channels`, `server.json` y el pin `pressjet@0.1.0-beta.7` del plugin.
2. Publicar el changelog en docs: `docs/changelog.md` que incluye `CHANGELOG.md`; apuntar a él
   el enlace "Changelog" de la cabecera (`mkdocs.yml` `extra.sections`) y los tres del sitio.
3. Reapuntar los otros 11 enlaces a GitHub que tienen página equivalente (lista en
   `audit/site.md` §1) y corregir los 8 anclajes internos que caen en contenido equivocado.
4. Sacar `documentation-audit.md` de la navegación pública; mover `cloud-validation.md` a
   *Deploy and operate*.
5. Corregir datos obsoletos: PAdES B-B en `/digital-signatures/` y en README de TS y Python;
   "PDF/A-2b, PDF/UA-1" y "PKCS#12 only" en `/features/`; "Latin, Greek and Cyrillic";
   20.000 frente a 10.000 nodos; `fontWeight`; "Linux CLI" donde hay macOS; "On main" donde
   ya es Beta 9; "build from source" donde hay imagen.
6. Un solo nombre: **PressJet** en todo (273 apariciones a revisar).
7. `CHANGELOG.md`: añadir nota de Beta 8 y las entradas de Cloud, etapas paralelas, constructor
   visual, herramienta de redacción y constructor de paquetes.
8. GitHub About (requiere tu visto bueno, es público): descripción y temas nuevos. Propuesta:
   "Self-hosted PDF infrastructure in Rust: render JSON or HTML to PDF, reusable templates,
   merge/redact/forms, PDF/A and PDF/UA, PAdES signatures and e-signature workflows. SDKs for
   TypeScript, Python, Go, PHP and Rust; WASM; MCP." Temas: `html-to-pdf`, `pdf-templates`,
   `esignature`, `digital-signature`, `pades`, `pdf-a`, `pdf-ua`, `factur-x`, `wasm`, `mcp`,
   `invoice`, más los actuales.

### Fase 1 · Catálogo como fuente única

1. Ampliar el esquema de `docs/capabilities.json`: `description` (una frase afirmativa),
   `docs` (URL de la guía), `group`, `limits` (separado de la descripción), `since`.
2. Añadir las entradas que faltan: cada bloque de Cloud, gráficos, lotes, almacén S3, registro
   de plantillas, constructor visual, herramientas web, organizar páginas, etapas paralelas,
   consola local, Helm, instalador, VS Code, métricas. Corregir las tres sobre-afirmaciones.
3. Generar desde el catálogo, con `scripts/check-docs.py --write`:
   - `docs/features.md`: todas las funcionalidades, una frase y enlace a su guía.
   - `docs/capabilities.md` con columna "Guide" (elimina 139 salidas a GitHub).
   - Tarjetas de `web/features/index.html` y `featureList` del JSON-LD del home.
   - `llms.txt` (todas las páginas de la navegación, con lista de capacidades al inicio) y
     `llms-full.txt` (docs concatenadas).
   - El bloque "What you can build" del README.
4. Servir desde `pressjet.dev` los esquemas JSON, los dos OpenAPI y un espejo `.md` por página.
5. Comprobaciones nuevas en `scripts/check-site.py`: toda página de la navegación está en
   `llms.txt`; todo `href` a GitHub está en una lista permitida; toda entrada del catálogo
   tiene descripción y guía; ninguna página pública contiene "pilot" fuera de una lista.

### Fase 2 · Plantillas

1. `docs/templates/index.md`: "PressJet tiene plantillas" y sus partes, con enlace a cada una.
2. Referencia de sintaxis con tabla de directivas, un ejemplo de cada una y lo que no existe.
3. Guía del registro: subir revisión → activar → renderizar → revertir, con curl y por SDK.
4. Galería con miniaturas, incluyendo las tres plantillas del paquete npm; unificar las dos
   páginas llamadas "Template gallery".
5. Añadir las rutas de plantillas a la tabla de `http-api.md`; `renderTemplate` en los cuatro
   README de SDK.
6. Sitio: página `/templates/`, entrada en la navegación, sección en home, y texto, cabecera y
   pie para `/template-builder/`.

### Fase 3 · Firma

1. Decidir nombres (ver decisiones) y aplicarlos en todas las páginas.
2. `docs/signing/index.md`: tres modos (tu base de datos, servidor de firma, Cloud), lista
   completa de lo incluido, diagrama, guía de decisión y capturas.
3. Dividir `cloud.md` en ~12 páginas: sobres, destinatarios y roles, autenticación del
   firmante, campos, plantillas y envío masivo, formularios, firma incrustada, webhooks,
   equipo y SSO, facturación, certificados y firma cualificada, auditoría y cumplimiento,
   operación. Redirecciones desde los anclajes antiguos.
4. Una página corta por integración: PostgreSQL, MySQL, MongoDB, SQLite, S3, SMTP, OIDC,
   Stripe, CSC, eID Easy, KMS/HSM, Vercel, Helm. Índice `docs/integrations.md`.
5. Renderizar `spec/cloud.openapi.yaml` como referencia; mapa de las tres APIs de firma.
6. Sitio: rehacer `/signing/` sobre los tres modos; actualizar `/digital-signatures/`.
7. Corregir las tablas que subestiman el servicio (2, 32 o 128 firmantes según la página).

### Fase 4 · Comparativa y preguntas frecuentes

1. `comparison.md`: matriz con columna PressJet para las ~70 capacidades de `audit/docs.md` §2,
   con "sí", "no" o "previsto" en cada celda, incluida la licencia.
2. Páginas "PressJet vs X": Forme, Gotenberg, Puppeteer/Playwright, WeasyPrint, react-pdf,
   DocRaptor, DocuSign, SignuDoc.
3. FAQ en docs y en el sitio con JSON-LD `FAQPage`: ¿tiene plantillas?, ¿firma tipo
   DocuSign?, ¿qué bases de datos?, ¿hay servicio alojado?, ¿qué licencia?, ¿qué no hace?
4. Responder explícitamente lo que hoy no se aborda: servicio alojado, PDF/X, Markdown,
   conversión a PDF/A de PDFs existentes, SMS, SDK de Cloud.

### Fase 5 · Referencia completa

1. Una página por SDK (TypeScript, Python, Go, PHP, Rust, WASM) generada desde su README;
   `sdk-design.md` a la navegación.
2. Referencia de CLI (todos los subcomandos y opciones) y de herramientas MCP.
3. Referencia HTTP renderizada desde `spec/openapi.yaml` (hoy la tabla cubre 17 de 51 rutas).
4. Guías que faltan: formularios AcroForm, códigos de barras, factura electrónica, organizar
   páginas, dibujo de página fija, VS Code, plugin de Claude Code, instalador, consola local,
   Helm, métricas.
5. Guía de actualización Beta 7 → Beta 9 (≈25 cambios marcados "Breaking").
6. Glosario, tabla única de límites, hoja de ruta en la navegación.
7. Cerrar los huecos del motor listados en `audit/engine.md` (1) y (2).

### Fase 6 · Sitio y metadatos

1. Home: título, descripción, OG y JSON-LD `SoftwareApplication` que nombren plantillas,
   firma electrónica, PAdES, estándares, operaciones, SDK, WASM, MCP y licencia.
2. Bloque de integraciones en home y `/features/` (lenguajes, frameworks, bases de datos,
   proveedores de claves, agentes).
3. Páginas nuevas: precios y licencia, comparar, índice de herramientas web.
4. Docs: descripción meta propia por página, OG, enlace de vuelta al sitio.
5. Enlazar desde el sitio las 41 páginas de docs que hoy no enlaza ninguna página.
6. Estilo: seguir el diseño "press room" ya elegido.

### Fase 7 · Registros de paquetes (se aplica al publicar; no publica nada)

1. Descripción, keywords, `homepage` y `documentation` nuevos para npm (`pressjet`,
   `@pressjet/wasm`, seis de plataforma), PyPI, Composer, módulo Go, seis crates,
   `server.json`, manifiesto del plugin y `SKILL.md`. Textos propuestos en `audit/sdks.md` B.
2. README para los paquetes de plataforma.
3. Ampliar `SKILL.md`: HTML, plantillas, unir, redactar, aplanar formularios, validar firmas.
4. Los cambios quedan en `main`; llegan a los registros con la siguiente publicación.

### Fase 8 · Tono

Reescribir la apertura de las ~40 páginas que empiezan con instrucción o descargo: primera
frase, qué hace; después, ejemplo; los límites, en una sección "Limits" al final. Prioridad:
`standards.md`, `performance.md`, `compatibility.md`, `signing.md`, `durable-jobs.md`,
`guides/tenancy.md`, `guides/pagination.md`.

### Verificación (después de cada fase y al final)

Repetir la prueba que falló: un agente sin contexto, solo con acceso web a `pressjet.dev`, el
README y los registros, responde 20 preguntas fijas (¿tiene plantillas?, ¿registro
versionado?, ¿firma con varios firmantes?, ¿firma incrustada?, ¿qué bases de datos?, ¿PAdES
B-LTA?, ¿Factur-X?, ¿qué SDK?, ¿qué no hace?…). Criterio: 20 de 20 correctas y con enlace a
`pressjet.dev`, no a GitHub. Además: MkDocs en modo estricto, `check-site.py`,
`check-docs.py` y las comprobaciones nuevas de la Fase 1.

## 5. Decisiones (tomadas 2026-12-06)

1. **"Pilot" desaparece.** El servicio de firma y los trabajos durables son "Beta", igual que
   el resto del producto. Se quitan los `badge: Pilot` y los títulos "pilot".
2. **Tres modos de firma:** **PressJet Sign** (servidor con páginas de remitente y firmante),
   **Signing API** (sin estado: tu aplicación guarda el sobre en su base de datos),
   **PressJet Cloud** (espacios de trabajo, equipos, SSO, facturación, firma cualificada).
3. **PressJet Cloud se presenta como plataforma de firma autoalojada** (decisión de Claude).
   Se describe lo que hace hoy, desplegado en tu infraestructura con la imagen Beta 9. No se
   anuncia un servicio alojado ni fechas. Los borradores de `docs/legal/` siguen fuera del
   sitio; su frase "does not exist yet" se cambia a "is not offered yet".
4. **Bases de datos: sin adaptadores.** El mensaje es: PressJet procesa el sobre y te devuelve
   el estado y los efectos; tú lo guardas como quieras en tu propio servidor. Lo probamos con
   PostgreSQL, MySQL, MongoDB y SQLite (recetas verificadas en CI y un ejemplo ejecutable).
   Nunca se escribe "adaptador" ni "soporta MySQL" como si fuera un conector empaquetado; la
   frase del home "Signing state lives in your PostgreSQL, MySQL or MongoDB" se reescribe así.
5. **GitHub About, temas y toda la comunicación se cambian.** Aprobado aplicar el About en la
   Fase 0.
7. **Precios:** la página dice solo la licencia y que es gratis autoalojado; sin planes de pago.
8. **Soporte:** GitHub Issues para bugs y Discussions (se activa en la Fase 0) para preguntas.
9. **Comparativas honestas:** matriz con sí/no por capacidad y páginas "PressJet vs X" que
   dicen también dónde gana el competidor y cuándo elegirlo.
6. **Orden:** 0 → 1 → 2 → 3 → 4 → 5 → 6 → 7 → 8. Cada fase en su rama desde `main` y su PR;
   paro al terminar cada fase para revisión y fusión.
