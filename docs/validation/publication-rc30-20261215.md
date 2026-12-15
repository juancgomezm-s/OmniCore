# Publicación e instalación verificada de rc.30 — 2026-12-15

## Integración y publicación

Por autorización expresa de Juan se integró el
[PR #14](https://github.com/juancgomezm-s/OmniCore/pull/14) en Main, commit
`9174ba61c7660a4d453399e4f9296f257a7fd4b0`, y se creó el tag
`v0.1.1-rc.30`. El árbol integrado coincide con el del PR probado localmente;
el merge no añadió cambios de código. El checkout de Main con trabajo de otra
sesión quedó intacto.

Se ejecutó exclusivamente
[release.yml, ejecución 49577119467](https://github.com/juancgomezm-s/OmniCore/actions/runs/49577119467)
para empaquetar, firmar y crear el borrador. Ambos jobs terminaron correctamente.
No se ejecutó `ci.yml`, no hubo reruns ni pruebas remotas. La consulta de runs
del commit confirmó únicamente ese workflow manual. La compilación nativa del
paquete utiliza la opción existente `-SkipNativeTests`.

La [rc.30](https://github.com/juancgomezm-s/OmniCore/releases/tag/v0.1.1-rc.30)
se publicó como preview el 15 de diciembre de 2026 a las 09:38:56 de Ciudad de
México, después de verificar el borrador. README y notas explican modalidades,
refresco de catálogo, instalación y actualización. No se afirma resuelto el
rechazo OAuth 429 de Anthropic.

## Validación del paquete

- Archivo: `omnicore-cli-0.1.1-rc.30-win-x64.tgz`, **58 051 723 bytes**.
- SHA-256: `ad3375e4485be6358e1358fa6ab1dab063c966ad1e1e38ebe67aea01d15a654b`.
- Manifest cotejado con versión, repositorio, tag, commit, plataforma, nombre,
  tamaño y hash del paquete descargado.
- Attestations de paquete y manifest verificadas con `gh attestation verify`,
  sus bundles y la confianza oficial del verificador; se exigieron repositorio,
  workflow `release.yml`, source-ref del tag, source-digest y signer-digest del
  commit exacto, y se rechazaron runners self-hosted.
- Se conservaron cinco assets: paquete, manifest, sus dos bundles Sigstore y
  raíz de confianza. Notas publicadas en UTF-8.
- Instalación npm en prefijo temporal, con scripts desactivados; smoke local
  aprobado: ayuda, simulación determinista, diario persistido/verificado y
  fixture WebP mediante stdio. Datos y configuración aislados, sin cuentas reales
  como fixtures ni llamadas de inferencia.

Validación de código previa en Windows x64, SDK .NET 10.0.403, Node.js 24.22.1 y
Python 3.12.10: build sin errores/advertencias, foco de visión 75 correctas y una
omitida por falta de soporte de symlinks, regresión previa 100/100 y
`python scripts/validate-local.py --scope quick` aprobado. No se acredita la
suite completa, otras plataformas ni percepción de una imagen por un modelo real.
Detalles en [el diagnóstico](chatgpt-vision-discovery-20261214.md) y
[la instalación local anterior](chatgpt-vision-local-install-20261214.md).

## Actualización de la instalación personal

Se utilizó el comando habitual `omni.cmd update`, sin parámetros adicionales.
La primera consulta, inmediatamente después de publicar, todavía anunció rc.29
y completó su instalación. No quedó una operación incierta: el recibo y la
versión instalada confirmaron ese resultado. Una consulta posterior de sólo
lectura (`update check --channel preview`) ya anunció rc.30 con el commit, tamaño
y hash correctos. Entonces se ejecutó `omni.cmd update` nuevamente y terminó
con `OmniCore actualizado a 0.1.1-rc.30`. Se conservan ambos logs; no se atribuye
al retraso inicial una causa de caché que no se haya demostrado.

- Versión final npm: `0.1.1-rc.30`; no queda el marcador `local-build.json`.
- **72 componentes** críticos coinciden con la instalación temporal probada.
- `omni.dll`: SHA-256 `05283156c02e23a04caee76547d642b5ab30c215d2d615693fa91cae2960c5f2`.
- Los **21 archivos** comparados de configuración y perfil conservan sus hashes.
  No se cambiaron mascota, panel compacto, fuente/ClearType, PATH ni runtimes.
- Un probe de sólo lectura cargó `OmniCore.Host.dll` desde la instalación real y
  confirmó `text,image` y formatos `Native,Grammar` para `gpt-6-luna` y
  `gpt-5.6-luna`, utilizando el catálogo refrescado el día anterior. No hubo
  inferencia ni uso de GPU.

Esta acta se añade después del tag; no modifica el commit origen del paquete,
sus firmas ni el tag publicado.

## Evidencia local

`%TEMP%/omnicore-publication-20261215-rc30/`: `verified.json`,
`installed-verified.json`, `installed-profiles.json`, manifest y paquete,
verificaciones Sigstore, notas, `release-watch.log`, logs de instalación/smoke,
`omni-update.log`, `update-check-after-publication.log`, `omni-update-rc30.log`,
hashes de preferencias y scripts exactos. No se copiaron credenciales al acta
ni a los paquetes.
