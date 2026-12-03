# Protección de firmas y formularios PDF

La rama local `feat/pdf-forms` se basa en `origin/release/beta-8` (`c48b93f`) en el worktree `/home/tony/pressjet-pdf-forms`. La implementación y las mediciones originales partieron de `cd689d3`. El worktree de `bench/jspdf` conserva sus cambios locales. Las dos entregas realizadas son la protección para las operaciones que reescriben documentos y la ampliación de AcroForms.

## Implementación

- `merge`, incluido `appendPdfs`, comprueba cada origen antes de incorporar sus páginas. Firma, redacción y edición de formularios comparten la detección de firmas. El control inspecciona los objetos PDF analizados, incluyendo diccionarios inline y objetos comprimidos. Una versión firmada o un catálogo con permisos se rechaza antes de devolver un PDF nuevo. [Detector](../crates/pressjet-engine/src/pdf_signature.rs) · [Fusión](../crates/pressjet-engine/src/merge.rs) · [Contrato HTTP](../docs/api/operations.md)
- `origin/main` ya generaba campos de texto y casillas. El escritor ahora genera también texto multilínea, grupos de radio, desplegables, listas con selección simple o múltiple y campos de firma vacíos. Escribe apariencias, valor actual y predeterminado, etiquetas y flags. Cuando hay orden de tabulación explícito, utiliza PDF 2.0 y orden por el array de anotaciones. HTML y JSON generan los mismos nodos de layout. [Widgets](../crates/pressjet-engine/src/layout/fields.rs) · [Apariencias](../crates/pressjet-engine/src/layout/form_appearance.rs) · [Conversión HTML](../crates/pressjet-html/src/build.rs) · [Esquema](../spec/document.schema.json)
- Las APIs Rust `export_form_values`, `import_form_values` y `flatten_form` trabajan sobre bytes. El formato JSON identifica campos jerárquicos por su nombre completo. La importación rechaza valores inválidos y cambios a campos de solo lectura. El aplanado pinta la apariencia guardada y conserva las anotaciones ajenas al formulario. Se reutilizan lopdf y el layout existente. [API pública](../crates/pressjet-engine/src/lib.rs) · [Edición](../crates/pressjet-engine/src/acroform.rs) · [Aplanado](../crates/pressjet-engine/src/form_flatten.rs)
- Hay un formulario HTML bilingüe ejecutable y un ejemplo Rust que genera, rellena y aplana. El contrato público especifica la geometría, los controles y las codificaciones admitidas. [Ejemplo HTML](../examples/forms/intake.html) · [Ejemplo Rust](../crates/pressjet-engine/examples/acroform.rs) · [Formato de documento](../docs/document-format.md) · [HTML](../docs/html.md)

## Evidencia

| Comprobación | Resultado |
|---|---|
| Suite del workspace con Rust 1.100 | 202 pruebas aprobadas. La regresión HTTP verifica 422 `invalid_document` en ambas rutas. La prueba de motor verifica una firma CMS y comprueba el rechazo en todas las posiciones de la lista. |
| CLI y muestra firmada | `merge` y `draw` finalizaron con código 1 y sin archivo de salida. El SHA-256 del original siguió siendo `014d575f147581b97c713735ceeb6e423ef0b6e3db0e032c152f6e380fb61eef`. Poppler 26.01.0 verificó el digest con `-nocert`. |
| Lectores PDF independientes | MuPDF 2.2 y PDFium (pypdfium2 5.15.2) editaron, guardaron y reabrieron los campos existentes del fixture. pypdf 7.2.0 leyó los valores del nuevo ejemplo HTML. PDFium y MuPDF reconocieron sus campos interactivos. pyHanko 0.38.2 aceptó el PDF certificado con la raíz de prueba y rechazó las variantes alteradas. |
| Piloto de firma | La prueba integral pasó con PostgreSQL 18.1 y SMTP de prueba en loopback. Verificó acceso de un solo uso, aislamiento de proyectos, invitaciones ordenadas, reintento con el mismo Message-ID, recibos tras reinicio y los paquetes finales de ambos destinatarios. |
| Ejemplo de aplanado | Poppler detectó AcroForm en la entrada y ningún formulario en la salida. Extrajo los dos renglones de texto rellenado tras el aplanado. La comparación de MuPDF dio 0 muestras RGB distintas de 1.454.112. |
| WebAssembly y esquema | `cargo check` aprobó el ejemplo `browser-sdk` para `wasm32-wasip1`. El árbol nativo emitido para el ejemplo HTML validó con el esquema JSON Schema 2020-12. |

Las pruebas están en [service.rs](../crates/pressjet-server/tests/service.rs), [sign.rs](../crates/pressjet-engine/src/sign.rs), [acroform.rs](../crates/pressjet-engine/src/acroform.rs) y [check-pdf-readers.py](../scripts/check-pdf-readers.py) y [check-native-signing.py](../scripts/check-native-signing.py).

## Rendimiento local

Se midió el CLI debug `bef06db8c65093cff0662e9bf986ba38ed659fc55e21300efd84c90a4a468548` en Linux x86-64, CPU lógica 2, en el mismo host compartido. Cada serie hizo tres calentamientos y 21 procesos nuevos por tamaño. RSS es el máximo observado del proceso en KiB. Texto y casillas miden los controles existentes. La segunda serie mezcla también los tipos nuevos, sin radios. Estas cifras describen el escalado local del candidato. El impacto frente al binario release de integración requiere dos compilaciones comparables en el mismo runner.

| Controles | Texto y casillas p50 / p95 ms | RSS máx. KiB | Mezcla p50 / p95 ms | RSS máx. KiB |
|---:|---:|---:|---:|---:|
| 0 | 5,94 / 6,42 | 30.984 | 5,14 / 5,91 | 30.864 |
| 2 | 6,18 / 7,09 | 31.720 | 5,65 / 6,20 | 31.848 |
| 20 | 7,32 / 8,77 | 32.176 | 6,71 / 7,89 | 32.224 |
| 100 | 14,38 / 16,40 | 33.700 | 13,71 / 14,13 | 33.824 |

[Script de medición](../bench/acroforms.py)

## Alcance pendiente

- Verificación manual del teclado, guardado y firma desde los visores de Acrobat Reader, Chrome y Firefox. PDFium y MuPDF acreditan las tareas realizadas sobre sus bibliotecas. Los widgets etiquetados para PDF/UA quedan en la fase de accesibilidad.
- La edición de texto y opciones usa apariencias Helvetica/WinAnsi compatibles. XFA, edición de fuentes Unicode arbitrarias y aplanado de formularios etiquetados requieren trabajo adicional. Los campos de firma vacíos se destinan a lectores compatibles. El flujo existente de firma de Pressjet sigue generando su propio campo de sellado.
- La detección de firma cubre las evidencias de la estructura activa que expone lopdf. El examen histórico de una firma eliminada de la tabla activa en una actualización incremental sigue pendiente. La firma incremental de aprobación sigue pendiente.
