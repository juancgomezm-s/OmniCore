# Comparación real de OAuth: Pi y OmniCore — 2026-11-27

**Evidencia posterior:** el [aislamiento controlado](anthropic-oauth-isolation-20261127.md)
reproduce 200 → 429 → 200 al retirar sólo el primer bloque de sistema de Pi,
y también al sustituir su texto por una identidad propia de OmniCore. Las
incertidumbres de este primer ensayo se precisan en ese informe posterior.

## Resultado

Con la misma credencial OAuth vigente, modelo y consulta, **Pi respondió `OK`
con HTTP 200 y OmniCore recibió HTTP 429**. Es una comparación real por el
protocolo nativo de Messages; no se ejecutó Claude CLI ni una respuesta simulada.

| Cliente | HTTP | Resultado | Identificador de petición |
| --- | --- | --- | --- |
| OmniCore, corte local `9ec6c407` | 429 | `rate_limit_error`; sin respuesta final | `req_011ChUGKSdX3WCmsCBh1b2sH` |
| Pi AI 1.6.1 original | 200 | Texto `OK`; stream finalizado, `stopReason=length` | `req_011ChUGKUVeKrFtFT94cfNhu` |

La terminación `length` de Pi corresponde al tope acotado de salida de esta
prueba; acredita que la API aceptó la generación y devolvió `OK`, no una
evaluación de respuestas largas o uso de herramientas.

## Condiciones iguales y procedencia

- Ejecución el 2026-11-27, aproximadamente 17:01, America/Mexico_City.
- Modelo `claude-sonnet-5-5`, verificado antes en el catálogo de la cuenta.
- Consulta `Responde exclusivamente OK.` y sistema de entrada `You are OmniCore.`.
- Tope de salida 64, sin herramientas, caché ni razonamiento solicitado.
- Un único intento de generación por cliente; cero reintentos. Primero OmniCore,
  después Pi. OmniCore no indicó `Retry-After`; si lo hubiera hecho, el
  comprobador habría omitido Pi para respetar esa espera.
- Endpoint oficial `https://api.anthropic.com/v1/messages?beta=true` en ambos.
- Se resolvió una sola credencial mediante el almacén nativo de OmniCore y se
  reutilizó en memoria. Pi comprobó en el envío que la credencial, modelo y
  consulta coincidían con los recibidos por el comprobador.
- No se persistieron tokens, no se importó la cuenta a la configuración de Pi
  ni se cambiaron los ajustes de la cuenta. El secreto se transfirió al proceso
  Node por un pipe privado; no por argumentos, archivos ni variables de entorno.
- No se usa API key de pago ni se consume GPU.

Se ejecutó `@earendil-works/pi-ai` **1.6.1**, instalado en una carpeta temporal
aislada con `--ignore-scripts --no-audit --no-fund`. Su dependencia exacta es
`@anthropic-ai/sdk` **0.129.0**. El código TypeScript incrustado en el source map
del módulo Anthropic coincide íntegramente con el Main revisado:
[`22bd36745215f065462394549ac25edf1b5dc671`](https://github.com/earendil-works/pi/blob/22bd36745215f065462394549ac25edf1b5dc671/packages/ai/src/api/anthropic-messages.ts).
SHA-256 de ese código:
`0783eb3f2e189ee8bffedf537e49080b5e4cd8c2b4c9cb8f14d41482a2d86a28`.

Se llamó al `stream` original de ese módulo. El observador de transporte no
modificó las cabeceras ni el cuerpo de Pi; limitó el destino al endpoint oficial,
rechazó redirecciones y registró sólo metadatos y la respuesta a la consulta
mínima. Pi añadió por sí mismo su bloque de identidad al sistema. El proveedor
productivo de OmniCore conservó su serialización e identidad configurada.

## Diagnóstico que permite esta comparación

1. La credencial no está globalmente invalidada y el modelo puede generar con
   esa cuenta: Pi consiguió una respuesta real segundos después del rechazo.
   No corresponde atribuir este resultado a un agotamiento general de la
   suscripción o a que el modelo no exista.
2. El 429 de OmniCore se produce al aceptar el POST, antes de obtener un stream
   SSE; no es un fallo del selector, del renderizado TUI o del lector de texto
   después de una generación aceptada.
3. El servidor trata de forma distinta los envíos de ambos clientes. Las
   diferencias constatadas siguen incluyendo el bloque de sistema y las
   cabeceras/beta de identidad de Pi, además del transporte SDK/Node frente a
   HttpClient/.NET. La ruta beta, versión de API, credencial, modelo y consulta
   ya coinciden.
4. El ensayo compara los clientes completos; no cambia un único factor por
   petición. Por tanto **no identifica todavía una cabecera o texto concreto
   como causa única del 429**, ni revela el motivo interno de Anthropic. El
   error sigue siendo `rate_limit_error` con mensaje genérico `Error`, sin fecha
   de reintento declarada. Los request-id permiten correlacionarlo con el proveedor.

El acceso de Pi funciona; **el OAuth nativo de OmniCore sigue sin aceptar la
generación de esta cuenta**. No se incorporó a OmniCore la identidad de otro
cliente ni se publicó una actualización presentando el problema como resuelto.

## Verificación y evidencia

Windows x64, .NET SDK 10.0.403 y Node.js 24.22.1. La construcción del comprobador
terminó con cero advertencias y errores. Antes del envío real, el módulo exacto
de Pi se comprobó con dos capturas de fixture, sin cuentas ni tráfico remoto.
El código productivo no cambió desde las 303 pruebas locales registradas en
[el acta previa](anthropic-pi-main-20261127.md); no se repitió esa suite por este
cambio exclusivamente documental.

Comandos del ensayo, desde la raíz de OmniCore:

```text
dotnet build <evidencia>/Comparison.csproj --verbosity quiet
node tools/evaluation/anthropic_wire_probe.mjs <modulo-Pi> <evidencia>/fixture-wire
dotnet <evidencia>/bin/Debug/net10.0/Comparison.dll
```

`<evidencia>` es
`C:\Users\juanc\AppData\Local\Temp\omni-pi-live-comparison-20261127`.
Se conservan `results.jsonl`, los comprobadores fuente, `build.log`, el lockfile
de dependencias y las capturas con credenciales ficticias. Los archivos de
evidencia no contienen la credencial real. El resultado del comprobador indica
que la comparación se ejecutó, **no que OmniCore haya aprobado aceptación**.

No se probaron conversaciones largas, otras cuentas, herramientas, TUI ni otras
plataformas. No se solicitó CI remota ni se alteró la instalación personal, Main
remoto o el trabajo de M9.
