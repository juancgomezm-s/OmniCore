# Anthropic OAuth nativo frente a Pi Main — 2026-11-27

**Evidencia posterior:** la [comparación real de ambos clientes](anthropic-pi-live-comparison-20261127.md)
con la misma credencial obtuvo **Pi HTTP 200 / `OK` frente a OmniCore HTTP 429**.
Las limitaciones de ejecución de Pi indicadas abajo corresponden al ensayo
anterior a esa comparación; no se presentan como el último resultado.

## Referencia exacta

Se revisó `earendil-works/pi` Main en el commit
`22bd36745215f065462394549ac25edf1b5dc671` (2026-11-27), en particular
[`anthropic-messages.ts`](https://github.com/earendil-works/pi/blob/22bd36745215f065462394549ac25edf1b5dc671/packages/ai/src/api/anthropic-messages.ts),
el proveedor, el flujo OAuth y la identidad del cliente. Esta revisión reemplaza
la referencia a Pi 1.1.0 para este ensayo; el acta anterior conserva su alcance.

El `package.json` de ese commit declara `@anthropic-ai/sdk` **0.129.0**.
Se descargó su paquete oficial de npm, se verificó la integridad SHA-512 declarada
por el registro y se leyó el código sin ejecutarlo. Esa versión del SDK usa
`anthropic-version: 2023-06-01`, igual que OmniCore. La fecha posterior encontrada
en Main del SDK no corresponde a la dependencia exacta de Pi y no se porta.

## Cambios del corte

- La ruta OAuth beta añade `?beta=true`, como `client.beta.messages.create` del
  SDK; la ruta API key estable y la beta desactivada conservan su URL.
- Se declara `Accept: application/json`.
- Las cabeceras adicionales de protección y cuenta requieren opciones explícitas;
  no se añaden por defecto al protocolo Bearer.
- Se recuperan los bloques `MessageRole.System` además de `Instructions`, sin
  perder el mensaje del Host ni el mensaje configurable publicado en rc.29.
- Se conservan tipo de error, identificador de petición y fecha de reintento
  como diagnóstico acotado. Un 429 no fuerza refresh ni cambia de identidad.
- No se acorta un `Retry-After` largo para reintentar antes de lo indicado.

## Diferencias que permanecen

Pi Main añade una identidad de Claude Code al sistema, User-Agent y cabeceras
de su ruta OAuth. OmniCore no incorpora esos identificadores de otro producto
para intentar superar el rechazo. Tampoco cambia la cuenta, usa una API key de
pago como respaldo ni ejecuta Claude CLI. La identidad ya configurada por el
usuario no se modifica durante la aceptación.

El parecido del transporte y un catálogo accesible no acreditan inferencia
aceptada. El 429 genérico tampoco demuestra agotamiento de cuota, un defecto
concreto del cuerpo o una política específica del proveedor.

## Validación del corte

La aceptación real se realiza aparte de los fixtures: sesión del usuario
autorizada, Messages nativo, modelo presente en el catálogo de la cuenta,
consulta mínima, sin herramientas ni GPU y sin reintentos de generación.
Se registra únicamente metadatos permitidos y si llegó una respuesta final.

La publicación queda condicionada a una respuesta final real de Claude por
OAuth nativo. No se acredita ese requisito con respuestas simuladas.

## Comparación de la petición mínima

Entrada normalizada: `hola`, `claude-sonnet-5-5`, 2048 tokens de salida,
sin herramientas, razonamiento ni caché. La columna Pi se obtiene de las
funciones `createClient`, `getBetaFeatures` y `buildParams` de Main fijado arriba
y de su dependencia exacta del SDK. La columna OmniCore corregido procede de
una captura del adaptador productivo con credenciales de fixture. No se afirma
haber ejecutado Pi Main con la cuenta real ni se reutiliza como prueba de Main
la captura histórica de Pi 1.1.0.

| Parte de la petición | Pi Main | OmniCore Main / rc.29 | Corte local corregido |
| --- | --- | --- | --- |
| Método | POST | POST | POST |
| Destino Messages | `/v1/messages?beta=true` | `/v1/messages` | `/v1/messages?beta=true` |
| Autenticación | Bearer OAuth, sin API key | Bearer OAuth, sin API key | Igual |
| `anthropic-version` | `2023-06-01` | `2023-06-01` | Igual |
| Accept explícito | `application/json` | No | `application/json` |
| Beta OAuth | Sí | Sí | Sí |
| Beta de Claude Code | Sí | No | No |
| User-Agent | Identifica Claude Code; versión fijada por Pi | Plantilla declarada por el usuario | Misma plantilla del usuario |
| `x-app` | Identifica ruta CLI | No | No |
| Cabecera de acceso directo desde navegador | Sí | No | No; el cliente es .NET nativo |
| Protección adicional / UUID de cuenta | No añadidos por Pi en su rama OAuth | Sí / si existe UUID | Sólo con opción explícita |
| `model`, `max_tokens`, `stream`, mensaje de usuario | Modelo elegido, 2048, true, bloque de texto `hola` | Misma estructura mínima | Misma estructura mínima |
| `system` | Identidad de Claude Code primero; después `You are OmniCore.` | `You are OmniCore.` en el ejemplo mínimo | Igual; además conserva mensajes de sistema del Host |
| Content-Type | `application/json` | `application/json; charset=utf-8` | Igual; el cuerpo se codifica en UTF-8 |

Pi también incorpora cabeceras de diagnóstico del SDK. No se presenta esta
tabla como igualdad byte a byte de todo HTTP, sino como comparación del contrato
de generación relevante al ensayo. El orden de propiedades JSON no altera ese
contrato. El prefijo de sistema de Pi es una diferencia de identidad, no una
instrucción funcional que OmniCore haya perdido al serializar.

## Resultado real y diagnóstico

Windows x64; .NET SDK 10.0.403, Node.js 24.22.1 y Python 3.12.10.

- `dotnet build OmniCore.slnx --no-restore --verbosity quiet`: aprobado,
  cero errores y advertencias.
- Foco C# Anthropic, OAuth, resiliencia, diagnóstico y regresión del mensaje
  configurable: **303 aprobadas, cero fallidas y omitidas**. Se ejecutó mediante
  `dotnet test --project tests/OmniCore.Tests/OmniCore.Tests.csproj --no-build
  --no-restore --filter 'FullyQualifiedName~AnthropicMessagesProvider|FullyQualifiedName~ClaudeOAuth|FullyQualifiedName~ModelProviderResilienceTests|FullyQualifiedName~ProviderFailureDiagnosticTests|FullyQualifiedName~AgentSystemPrompt|FullyQualifiedName~ClaudeAccountConfigurationTests'
  --parallel none --output Normal --no-progress`, con datos/configuración aislados.
- `python scripts/validate-local.py --scope quick`: aprobado;
  `%TEMP%/omnicore-local-validation-6b_bu2yq/summary.json`.
- Se reconstruyó el comprobador contra los ensamblados corregidos antes del ensayo
  real. Una única generación, 64 tokens máximos, sistema `You are OmniCore.`,
  usuario `Responde exclusivamente OK.`, sin herramientas, caché ni razonamiento.
  Usa el proveedor nativo y la sesión autorizada; no ejecuta Claude CLI.
- Sesión vigente, scope de suscripción y modelo reconocido por el catálogo.
  La URL beta y la ausencia por defecto de las dos cabeceras opcionales quedaron
  verificadas en el envío real; no se sustituyó la identidad configurada.
- **Aceptación fallida:** HTTP 429, `rate_limit_error`, mensaje genérico `Error`,
  request-id `req_011ChUENJZCRqspxAZkAtYrf`. Sin `Retry-After` ni cabeceras de
  límite de Anthropic. No llegaron texto final ni finalización SSE.

El rechazo ocurre en el POST de generación, antes de aceptar un stream SSE;
no lo producen el selector TUI ni el renderizado de la respuesta. Las diferencias
de ruta y cabeceras auxiliares se corrigieron sin eliminar el 429. Quedan
diferencias de identidad respecto de Pi Main, pero **este ensayo no demuestra
que sean la causa**. Tampoco permite concluir cuota agotada o mensaje mal formado.
Determinar la razón interna del rechazo requiere detalle del proveedor asociado
al request-id; el servidor no lo suministró en esta respuesta. No se repiten
peticiones ni se cambian identidad o credenciales para forzar la aceptación.

Evidencia local: `%TEMP%/omni-pi-native-audit-20261127/` (`build.log`, `tests.log`,
`wire/`, `native-result.jsonl` y las fuentes exactas revisadas). SHA-256 de
`api-anthropic-messages.ts`:
`0783eb3f2e189ee8bffedf537e49080b5e4cd8c2b4c9cb8f14d41482a2d86a28`.

La suite completa, Linux/macOS, inferencia con herramientas y ejecución real
de Pi Main no se probaron en este corte. No se solicitó CI remota ni se publicó
otra actualización. M9 y la instalación personal permanecen sin cambios.
