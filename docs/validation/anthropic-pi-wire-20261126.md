# Comparación Anthropic con Pi — 2026-11-26

## Evidencia y alcance

Juan informó que los modelos ya aparecen, pero `claude-sonnet-5-5` devuelve
`ModelProviderException: provider RateLimited: #429: Error` al enviar `hola`.
Su captura de Claude muestra 1 % de uso de sesión y 67 % semanal. No hay evidencia
para afirmar que esos cupos estén agotados. Tampoco el mensaje genérico permite
atribuir el 429 a una causa concreta.

Se leyó el paquete **@earendil-works/pi-ai 1.1.0** instalado y se contrastó con
[su fuente oficial versionada](https://github.com/earendil-works/pi/blob/v1.1.0/packages/ai/src/api/anthropic-messages.ts).
El repositorio antiguo `badlogic/pi-mono` redirige a `earendil-works/pi`.

`tools/evaluation/anthropic_wire_probe.mjs` importa el serializador instalado de
Pi y captura dos peticiones mediante un `fetch` en memoria: credenciales falsas,
destino `fixture.invalid`, reintentos desactivados y respuesta 429 de fixture.
No se ejecuta el agente, ni se leen sus cuentas/configuración, ni hay inferencia
o tráfico remoto. El script acepta la ruta al módulo y un directorio nuevo de
salida; no incorpora rutas particulares del equipo al producto.

## Comparación observada

Con `hola`, instrucciones `You are OmniCore.`, límite 2048 y caché desactivada,
el **cuerpo JSON mínimo de OmniCore coincide exactamente con el de Pi por API key**:
`model`, `max_tokens`, `stream`, `system` y `messages`.

| Elemento | Pi 1.1.0 | OmniCore / ajuste |
| --- | --- | --- |
| Endpoint | Messages nativo; SDK beta añade `?beta=true` | Messages nativo; no se cambia el protocolo a OpenAI |
| Versión | `2023-06-01` | Igual |
| Usuario | `messages[].role=user`, bloque de texto `hola` | Igual en el fixture mínimo |
| Instrucciones | Se extraen al campo `system` | Se corrige la pérdida de mensajes neutrales `MessageRole.System` además de `Instructions`; sin bloques vacíos |
| Caché de sistema | Breakpoints de caché según configuración | Se conserva un breakpoint en el último bloque, respetando el presupuesto existente |
| OAuth | Pi añade identidad de Claude Code, User-Agent `claude-cli`, `x-app: cli` y beta específica de Claude Code | Conserva la identidad declarada por el usuario y la beta OAuth existente |
| API key | No usa los añadidos de identidad OAuth | Se conserva la separación de métodos; no hay cambio de credencial ni proveedor de respaldo |

La diferencia de identidad OAuth es real y pertinente, pero **la captura simulada
no prueba la causa del 429 de la cuenta de Juan**. El ensayo compara un mensaje
mínimo conocido; no captura la petición fallida que salió de su otro equipo.

ADR-0011 excluye expresamente «el prefijo de system "You are Claude Code…"» y las
cabeceras de identidad del otro cliente. No se copian para hacer pasar OmniCore
por el cliente oficial. La [documentación vigente de Anthropic](https://code.claude.com/docs/en/legal-and-compliance#authentication-and-credential-use)
distingue el OAuth de sus aplicaciones nativas del acceso de aplicaciones de
terceros. La posible ruta por binario oficial requiere una decisión de integración;
no se cambia silenciosamente la suscripción por una API key con consumo separado.

## Correcciones locales

- Se preservan instrucciones de mensajes con rol `system` en el bloque nativo de
  sistema y se descartan sólo textos vacíos. Bloques de sistema no textuales
  fallan explícitamente. Se conserva el modelo elegido, salida y conversación.
- Una ruta OAuth cuya fuente de credenciales no está disponible falla antes de
  HTTP; no manda una petición anónima ni consulta una API key alternativa.
- Los errores HTTP conservan un conjunto acotado de metadatos: tipo de error,
  request-id y Retry-After. No se copian cabeceras arbitrarias ni credenciales.
- El diagnóstico 429 de CLI/TUI, en es/en/fr/it, distingue datos conocidos de
  desconocidos. No presenta cuota agotada como conclusión del código HTTP.
- Una espera indicada por el proveedor mayor al máximo automático devuelve el
  control con su fecha de reintento; no bloquea durante horas ni adelanta el envío.

## Validación

Windows x64, SDK .NET 10.0.403, datos/configuración aislados, sin GPU ni cuentas
reales. Compilación completa sin errores ni advertencias.

- Foco Anthropic/OAuth, resiliencia, diagnóstico en cuatro idiomas y deadline:
  **96 aprobadas, 0 fallidas, 0 omitidas**.
- Regresión de adaptadores OpenAI/Chat compatible y reserva de reintentos:
  **105 aprobadas, 0 fallidas, 0 omitidas**.
- Captura Pi API-key/OAuth: dos transportes de fixture, cero peticiones de red.
- Comparación estructural con Python de los cuerpos mínimos: igualdad exacta.
- `python scripts/validate-local.py --scope quick`: aprobado;
  `%TEMP%/omnicore-local-validation-2ibiyvza/summary.json`.
- `git diff --check`: aprobado.

Evidencias preservadas:

- `%TEMP%/omni-pi-anthropic-wire-20261126-8ec76f7501654287876df6e851da57e9/`
- `%TEMP%/omni-anthropic-20261126-verified-518690087c6a4002b01bdd6f8d39f895/tests.log`
  y `wire/omnicore-hola.json`.
- `%TEMP%/omni-anthropic-regression-48bd6412a19d4d28b0ae7fbe3ab085a1/tests.log`.

No se afirma que el 429 real esté resuelto. No se publica otra release ni se
certifica inferencia de la cuenta, suite completa u otras plataformas con este
ensayo. M9 y la instalación personal permanecen sin cambios.
