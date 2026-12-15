# Instalación local de la corrección de visión — 2026-12-14

## Resultado

Por solicitud de Juan se actualizó el comando habitual `omni` a
`0.1.1-rc.29+local.e53c502a`, desde `0.1.1-rc.29+local.1ceeb772`.
Fuente: `e53c502a61c80704f22f20a94041cb0f9e73450f`. README actualizado con
modalidades, prioridad de configuración, refresco del catálogo y navegación de
la cuenta Claude. Los cambios incluyen la reparación previa del formulario y
diagnósticos pendientes de publicar; no se afirma resuelto el rechazo OAuth 429.

`omni.cmd model refresh` desde la instalación nueva terminó con seis modelos
disponibles. Un probe de sólo lectura cargó **OmniCore.Host.dll de la instalación
personal**, mediante referencias directas a sus ensamblados, y resolvió:

| Modelo | Modalidades efectivas | Formatos de herramientas |
|---|---|---|
| `gpt-6-luna` | `text`, `image` | `Native`, `Grammar` |
| `gpt-5.6-luna` | `text`, `image` | `Native`, `Grammar` |

No se hizo inferencia ni se utilizó GPU. El refresco utiliza la cuenta real
únicamente para descubrimiento; no se usó como fixture. La configuración de
modalidades explícita sigue teniendo prioridad sobre los metadatos descubiertos.

## Construcción y aceptación

Windows x64, SDK .NET 10.0.403, Node.js 24.22.1, Python 3.12.10.

- Compilación de solución y regresión de visión: [acta del arreglo](chatgpt-vision-discovery-20261214.md),
  75 correctas y una omitida por falta de soporte de enlaces simbólicos.
- Regresión adicional de los cambios previos a publicar: 100/100 correctas,
  sin omisiones. Foco en OAuth/transporte Anthropic, resiliencia y diagnósticos,
  configuración de Claude, teclado del formulario y localización.
- `python scripts/validate-local.py --scope quick`: aprobado, sin acreditar la
  suite completa ni otras plataformas.
- Fuente exportada con `git archive` a una copia temporal; `dotnet publish`
  Release/net10.0/win-x64 framework-dependent, sin AppHost, con versión local
  explícita. No se modificó el checkout de Main ni sus cambios ajenos.
- Se reutilizó el componente de escritorio ya verificado de rc.29, SHA-256
  `caa35aeb93d11c55904b35b1fab08660999a6e18779a5babcf8ade6dfb68d4d8`.
  Se comprobó que su fuente no cambió desde el tag rc.29. El pin se adecuó sólo
  en la copia temporal de construcción y `verifyPublishedDesktop` aprobó;
  no se deshabilitó la verificación ni se reconstruyó Rust.
- Paquete `omnicore-cli-0.1.1-rc.29+local.e53c502a.tgz`, 58 036 092 bytes,
  SHA-256 `42cbb080ba7b7f6f5e92eb3d545dc232fa35dfe53289a18cf538df7bd07bf2d2`.
- Instalación npm en prefijo temporal con `--ignore-scripts --no-audit --no-fund`.
  `python <copia>/scripts/smoke-npm-install.py <prefijo-temporal> <evidencia>`:
  aprobado (ayuda, simulación, diario persistido/verificado y fixture WebP), con
  datos/configuración aislados y sin proveedores reales.
- Se aplicó el mismo archivo al prefijo personal existente. 73 componentes
  críticos coinciden con la instalación temporal probada. Ayuda del lanzador
  instalado aprobada con datos aislados. SHA-256 de `omni.dll` instalado:
  `a3e9e0f803fbe9c70bffaf222a6f67fdb80f854303001cad02ae461fa7116ce0`.
- Los 20 archivos comparados de configuración/perfil conservan sus hashes,
  también después del refresco; la caché de modalidades descubiertas se creó
  por ese comando. Mascota, panel compacto, terminal actual y perfil de fuente
  permanecen conservados. No se cambiaron Node.js, .NET ni PATH.
- Se guardó un paquete de recuperación de la instalación anterior, sin copiar
  sesiones o credenciales al paquete. El script restaura ese paquete si falla
  la instalación o la comprobación posterior; no fue necesario restaurarlo.

Las versiones locales con `+` conservan el comportamiento de desarrollo del
updater de arranque. Este corte no acredita una actualización por `omni update`,
una imagen enviada a un proveedor real, suite completa, CI ni Linux.

## GitHub y publicación pendiente

Código y README están en `codex/chatgpt-vision-20261214` y el
[PR #14](https://github.com/juancgomezm-s/OmniCore/pull/14), como borrador.
La revisión automática rechazó el comando que proponía push directo a Main,
crear/publicar el tag rc.30 y despachar `release.yml`, indicando que requiere
autorización explícita para ejecutar ese workflow. El comando rechazado no
se ejecutó. Como alternativa segura se publicó solamente la rama y el PR;
no se modificaron Main, tags ni workflows, ni se solicitaron pruebas remotas.
La release rc.30 y su disponibilidad mediante `omni update` están pendientes
de esa aprobación y de construir/verificar/publicar el paquete firmado.

El 2026-12-15 Juan autorizó expresamente esos pasos. La integración, firmas,
publicación y actualización efectiva a rc.30 están registradas en
[el acta de publicación](publication-rc30-20261215.md).

## Evidencia

`%TEMP%/omni-publication-vision-20261214/` conserva `prepared.json`,
`installed.json`, `installed-profiles.json`, `preferences-before.json`, scripts
de preparación/instalación, logs de compilación/empaquetado, smoke, refresco,
regresión previa y paquete de recuperación. No contiene copias de credenciales.
