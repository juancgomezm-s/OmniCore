# Aislamiento controlado del 429 de Anthropic — 2026-11-27

## Hallazgo reproducible

En esta cuenta, modelo y ruta OAuth, retirar el primer bloque de sistema que
añade Pi cambia una petición aceptada (HTTP 200) por un rechazo HTTP 429.
Sustituir sólo el texto de ese bloque por una identidad propia de OmniCore,
manteniendo los dos bloques, produce el mismo rechazo. Los controles originales
anteriores y posteriores a cada variante vuelven a HTTP 200.

Esto identifica **una diferencia de contenido que basta para reproducir el 429
en la petición de Pi**. No demuestra que sea la única diferencia que deba
resolverse en OmniCore ni expone el motivo interno del servidor. Ese bloque
declara la identidad del cliente oficial de Anthropic; no se incorpora a
OmniCore para superar el rechazo.

## Método y resultados reales

Se mantiene la cuenta OAuth del usuario, `claude-sonnet-5-5`, consulta
`Responde exclusivamente OK.`, sistema de entrada `You are OmniCore.`, salida
máxima 64, sin herramientas ni caché y sin razonamiento solicitado. Cada ensayo
tiene un intento, sin refresh forzado ni reintentos de generación. Los controles
de cada serie comparten exactamente la credencial resuelta una vez en memoria.
No se persistieron tokens ni se ejecutó Claude CLI; no se usa GPU ni API key.

Primero se captura en memoria la petición productiva de OmniCore y se envía
también con Node, conservando el cuerpo y las cabeceras declaradas. Sólo cambia
el transporte, incluidos los encabezados implícitos propios de cada biblioteca.

| Experimento | HTTP | Request-id |
| --- | --- | --- |
| OmniCore / HttpClient .NET | 429 | `req_011ChUHDuB9UFr9ZskGfFY3P` |
| Misma petición de OmniCore / fetch Node | 429 | `req_011ChUHDw8id6aMf18Qhmwhz` |

El cambio de transporte, por sí solo, **no elimina el rechazo**.

A continuación se usa el módulo Anthropic original de Pi AI 1.6.1. Su código
embebido coincide íntegramente con
[Pi Main `22bd36745215f065462394549ac25edf1b5dc671`](https://github.com/earendil-works/pi/blob/22bd36745215f065462394549ac25edf1b5dc671/packages/ai/src/api/anthropic-messages.ts),
como se verificó en [la comparación real previa](anthropic-pi-live-comparison-20261127.md).
Se modifica exclusivamente la variante indicada del primer bloque de sistema,
conservando las cabeceras, modelo, mensaje, resto del cuerpo, SDK y transporte.
El tamaño del cuerpo se recalcula normalmente; no se reutiliza un Content-Length
que corresponda al cuerpo original.

| Experimento | HTTP | Request-id |
| --- | --- | --- |
| Pi original, control anterior | 200 | `req_011ChUHEj9gSMH4Sma6arF3J` |
| Pi, sólo se retira su primer bloque de sistema | 429 | `req_011ChUHEohGjeQnRFKhYcN5o` |
| Pi original, control posterior | 200 | `req_011ChUHEpDmdkKw5d3tz9dHt` |
| Pi original, segundo control anterior | 200 | `req_011ChUHNRciKrwXEmnWznNm3` |
| Pi, sólo se sustituye ese texto por `You are OmniCore, an independent assistant.` | 429 | `req_011ChUHNWSAoCC3a5mhfhaR3` |
| Pi original, segundo control posterior | 200 | `req_011ChUHNX29PUKKTRzTobJUJ` |

En las respuestas 429 se observó `rate_limit_error`, mensaje genérico `Error`
y ausencia de `Retry-After`. Si se hubiera declarado una espera, el comprobador
habría detenido los envíos posteriores. En los controles 200 la salida terminó
por el tope `length`; hubo controles sin texto visible y otros con texto distinto
de `OK`. Por tanto se acredita **aceptación HTTP**, no que esos controles hayan
completado correctamente una respuesta textual. La respuesta exacta `OK` de Pi
se acreditó en el ensayo previo; OmniCore no la ha obtenido.

## Diagnóstico y límite de la corrección

- El problema no se explica por el catálogo, una credencial globalmente inválida,
  un agotamiento general de la cuenta o el renderizado TUI: los controles de Pi
  son aceptados entre los rechazos, usando la misma credencial y modelo.
- Usar Node conservando la petición de OmniCore no resuelve el 429.
- Conservar dos bloques y cambiar sólo el texto del primero también reproduce
  el 429: la cantidad de bloques, por sí sola, no explica la diferencia.
- El contenido del primer bloque es un factor determinante en este ensayo.
  No se han probado todas las variantes de texto, otras cuentas o cabeceras
  individuales, ni se atribuye una regla interna universal al proveedor.

Se corrige el diagnóstico de CLI/TUI, en es/en/fr/it: un HTTP 429 no confirma por
sí solo cuota agotada ni explica la causa del rechazo. ADR-0011 rev. 7 distingue
login/catálogo de aceptación real de generación y evita declarar paridad total
de identidad con Pi. No se cambia la identidad del usuario ni se añade la
identidad de Claude Code al proveedor de OmniCore.

La [documentación de Anthropic sobre uso de credenciales](https://code.claude.com/docs/en/legal-and-compliance#authentication-and-credential-use)
reserva el OAuth de suscripción a sus aplicaciones nativas y distingue el acceso
de terceros mediante API o proveedores admitidos. Incorporar la identidad del
cliente oficial a OmniCore para superar este rechazo no es la corrección que se
entrega. No se cambia silenciosamente la ruta a una API con facturación separada
ni al CLI, que el usuario excluyó.

**La generación OAuth nativa de OmniCore sigue sin aceptación real y no se
publica una actualización presentándola como corregida.**

## Validación y evidencia

Windows x64, SDK .NET 10.0.403, Node.js 24.22.1. Antes del envío real, el
comprobador se compiló sin errores ni advertencias y se validaron sus variantes
con un fetch de fixture en memoria; cero red y sólo credenciales falsas en ese
control. Las pruebas reales se ejecutaron por separado, aproximadamente entre
17:13 y 17:17 del 2026-11-27, America/Mexico_City.

Evidencia: `%TEMP%/omni-oauth-isolation-20261127/`, incluyendo los comprobadores,
`mirror-results.jsonl`, `system-results.jsonl`, `honest-system-results.jsonl` y
los logs de construcción/validación. Los archivos de evidencia no contienen el
token real; el cuerpo con autenticación se compartió sólo por un pipe privado.

Comandos reales del comprobador, sin argumentos con credenciales:

```text
dotnet build <evidencia>/Isolation.csproj --verbosity quiet
dotnet <evidencia>/bin/Debug/net10.0/Isolation.dll mirror
dotnet <evidencia>/bin/Debug/net10.0/Isolation.dll remove-system
```

La última serie usa el mismo último comando con
`OMNICORE_ISOLATION_SYSTEM_CONTROL=honest-text` en su proceso. No es una opción
del producto ni cambia la configuración del usuario.

`dotnet build OmniCore.slnx --no-restore --verbosity quiet`: aprobado con cero
errores y advertencias. Con datos/configuración aislados, el foco C# de
`ProviderFailureDiagnosticTests`, `RuntimeCompletionLocalizationTests`,
`LocaleCatalogCoverageTests` y `PreferencesLocaleContractTests` pasó **30/30**,
cero fallos u omisiones, mediante `dotnet test --project
tests/OmniCore.Tests/OmniCore.Tests.csproj --no-build --no-restore --filter
'FullyQualifiedName~ProviderFailureDiagnosticTests|FullyQualifiedName~RuntimeCompletionLocalizationTests|FullyQualifiedName~LocaleCatalogCoverageTests|FullyQualifiedName~PreferencesLocaleContractTests'
--parallel none --output Normal --no-progress`.

No se volvió a enviar una generación real después del cambio de texto de
diagnóstico: ese cambio no modifica la petición ni resuelve su rechazo. No se
ejecutan CI remota ni suite completa. La instalación personal, Main remoto y el
trabajo ajeno de M9 se conservan.
