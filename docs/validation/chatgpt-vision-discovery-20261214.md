# Detección de visión de ChatGPT/Luna — 2026-12-14

## Hallazgo y corrección

El catálogo de la cuenta anuncia `input_modalities: ["text", "image"]` para
`gpt-6-luna` y `gpt-5.6-luna`. Sus entradas locales no declaraban
`inputModalities`. El descubridor descartaba las modalidades del catálogo y
`ConfigLoader` aplicaba el valor de reserva `["text"]`. El perfil efectivo,
los adjuntos y la disponibilidad de `media.read` heredaban esa pérdida.
No era una comprobación de la capacidad real del modelo.

Ahora `ChatGptModelCatalog` recoge las modalidades y el registro las conserva
en la caché reemplazable de metadatos de cuenta existente. Al cargar un modelo,
se aplica esta prioridad:

1. `inputModalities` explícito del usuario.
2. Modalidades del catálogo de la misma ruta ChatGPT/Codex y proveedor.
3. Reserva de sólo texto cuando no hay información utilizable.

Para catálogos Codex antiguos que omiten el campo se conserva su valor de
compatibilidad documentado: texto e imagen. El campo explícito de sólo texto
se respeta; los formatos inválidos no habilitan visión. Referencia:
[ModelInfo/InputModality del protocolo oficial de Codex](https://github.com/openai/codex/blob/main/codex-rs/protocol/src/openai_models.rs).

La capacidad no se adivina por el nombre, tamaño ni etiqueta de modelo frontera.
`supports_image_detail_original` describe un detalle de calidad, no sustituye
las modalidades. El adaptador Responses ya tenía serialización nativa de
imágenes. Se conservan sus restricciones y las del arnés; no se habilita
generación de imágenes, otros proveedores ni permisos de herramientas.
Los YAML personales permanecen intactos. El dato descubierto entra en vigor
al actualizar el catálogo con el código corregido y cargar el perfil siguiente.

## Comprobaciones locales

Windows x64; SDK .NET 10.0.403, Node.js 24.22.1, Python 3.12.10.

- `dotnet build OmniCore.slnx --no-restore --verbosity quiet`: aprobado,
  cero errores y advertencias.
- `dotnet test --project tests/OmniCore.Tests/OmniCore.Tests.csproj --no-build
  --no-restore --filter 'FullyQualifiedName~ChatGptModelCatalogTests|FullyQualifiedName~ChatGptVisionCatalogTests|FullyQualifiedName~ModelCatalogRegistrationTests|FullyQualifiedName~MediaReadToolTests|FullyQualifiedName~ModelPolicyProfileControlsTests|FullyQualifiedName~ModelCatalogPreferencesHostTests'
  --parallel none --output Normal --no-progress`: 75 correctas, cero fallos,
  una omitida. `MediaReadToolTests.Path_read_rejects_a_reparse_link_before_CAS_when_the_platform_can_create_one`
  se omite porque el entorno no permite crear el enlace simbólico (IOException).
  Datos y configuración de pruebas aislados.
- `python scripts/validate-local.py --scope quick`: aprobado. Sólo cubre
  empaquetador npm y pruebas Python; no equivale a la suite C# completa.
- `git diff --check`: aprobado.

La regresión cubre lectura del catálogo, registro, recarga, perfil efectivo,
disponibilidad de `media.read`, prioridad del YAML explícito, refresco que retira
visión, cachés anteriores/corruptas y aislamiento por endpoint/perfil/proveedor.

Evidencias locales:

- `%TEMP%\omni-vision-build-20261214.log`
- `%TEMP%\omni-vision-audit-20261214\tests.log`
- `%TEMP%\omnicore-local-validation-vybhbr9b\summary.json`

## Catálogo real, sin inferencia

Se consultaron exclusivamente los endpoints oficiales de descubrimiento mediante
el proveedor OAuth nativo de OmniCore. `/v1/models` devolvió 403 y el fallback
existente `/backend-api/codex/models` devolvió 200. La primera tentativa del probe
falló con ApplicationException antes de obtener datos; la segunda terminó
correctamente. No se atribuye a ese error inicial una causa no demostrada.
Se observaron estos metadatos, sin guardar tokens ni identificadores de cuenta:

| Modelo | `input_modalities` presente | Valor anunciado y conservado por el parser |
|---|---|---|
| `gpt-6-luna` | Sí | `text`, `image` |
| `gpt-5.6-luna` | Sí | `text`, `image` |

Ambos anunciaron también `supports_image_detail_original: true`.
El probe no registró el catálogo en la configuración personal.

No se hizo inferencia ni se utilizó GPU. No se certifica percepción de una
imagen real, suite completa, Linux, empaquetado ni instalación con estos checks.
La instalación personal sigue en `0.1.1-rc.29+local.1ceeb772`; esta corrección
se realizó sólo en el checkout autorizado, sin publicación, CI remota ni cambios
en Main/M9 u otros productos.

La instalación y publicación de rama solicitadas después de este diagnóstico
se registran en [el acta de instalación local](chatgpt-vision-local-install-20261214.md).
