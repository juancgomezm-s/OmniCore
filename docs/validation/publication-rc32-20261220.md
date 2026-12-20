# Publicación de la corrección de conversaciones — rc.32, 2026-12-20

## Integración

Por solicitud expresa de Juan se integró el
[PR #15](https://github.com/juancgomezm-s/OmniCore/pull/15) en Main y se creó
`v0.1.1-rc.32`, origen exacto
`5fd487a903fabbe9e8ecfb4b9db7c78e2d058c3e`. El árbol del merge coincide con el
de la rama validada. Se conservan los avances de OmniDesktop 0.7.28 y su MCP
opcional de rc.31. El checkout ajeno de Main no se modificó.

El selector permite crear o retomar otra conversación después de recuperar un
turno incompleto sin ejecución viva, conservando su historial pendiente. Las
ejecuciones reales y los writer leases de otras instancias siguen protegidos.
Diagnóstico y aceptación del parche local en
[el acta del arreglo](conversation-recovery-navigation-20261220.md).
README actualizado con comportamiento e instalación de rc.32.

## Construcción, firmas y aceptación

Sólo se ejecutó [release.yml, run 50668265137](https://github.com/juancgomezm-s/OmniCore/actions/runs/50668265137)
para empaquetar, firmar y crear el borrador. Ambos jobs terminaron correctamente;
no hubo CI remota, reruns ni cambios de triggers. Los tests nativos están omitidos
en ese flujo mediante la opción existente `-SkipNativeTests`.

- Paquete: `omnicore-cli-0.1.1-rc.32-win-x64.tgz`, **59 325 287 bytes**.
- SHA-256: `a7c00a787c1b85c19a8e79a490970bd47cf59c47db815a113ccb9fa2b2da211f`.
- Manifest cotejado con repositorio, versión, tag, commit, plataforma, nombre,
  tamaño y hash del archivo descargado.
- Attestations de paquete y manifest verificadas con `gh attestation verify`,
  los bundles y confianza oficial del verificador. Se exigieron repositorio,
  workflow oficial, source-ref del tag y source-digest/signer-digest del commit
  exacto, rechazando runners self-hosted.
- Instalación npm del candidato en prefijo temporal con scripts desactivados;
  smoke local de ayuda, simulación, journal y WebP aprobado con datos/configuración
  y directorios de agentes aislados.
- Un probe de los ensamblados de ese paquete creó un Run/Lane/Turn válido sin
  cierre de paso de modelo. `conversation.new` y `conversation.resume` devolvieron
  `ok`; se conservó la secuencia original sin añadir cierre ni abandono.
  También se verificó el pin de escritorio embebido en Host contra su ejecutable
  y el pin del MCP contra su binario. No se ejecutó el control de escritorio.

Validación de código previa en Windows x64: build sin errores/advertencias,
**86/86** regresiones focales sin omisiones y
`python scripts/validate-local.py --scope quick` aprobado. No se acredita suite
completa ni otras plataformas. No hubo inferencia ni uso de GPU en esta tarea.

## Publicación y disponibilidad

La [rc.32](https://github.com/juancgomezm-s/OmniCore/releases/tag/v0.1.1-rc.32)
se publicó como preview el 20 de diciembre de 2026 a las 13:24:31 de Ciudad de
México, después de verificar el borrador. Incluye cinco assets: paquete, manifest,
sus dos bundles Sigstore y raíz de confianza, con notas UTF-8.

La CLI instalada, con estado de comprobación aislado, ejecutó
`omni.cmd update check --channel preview` y detectó rc.32 con commit, tamaño y
hash correctos. Entorno compatible: .NET Runtime 10.0.14 y Node.js 24.22.1.
La instalación local es un parche de desarrollo y ese estado se identifica como
tal; el comando habitual `omni update` admite esta ruta y no requiere parámetros
adicionales para descargar la release publicada.

No se aplicó rc.32 a la instalación personal durante esta publicación: queda
disponible para la prueba de actualización del usuario. Configuración, sesiones,
mascota, fuente/ClearType y preferencias personales no se modificaron.
Esta acta se añade después del tag y no cambia el origen firmado del paquete.

Evidencia local: `%TEMP%/omnicore-publication-20261220-rc32/`, con `verified.json`,
manifest, paquete, bundles, verificación de firmas, smoke, `navigation-acceptance.json`,
`update-check.log`, notas, scripts y `release-watch.log`.
