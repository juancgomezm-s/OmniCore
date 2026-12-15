# Visión real de Luna mediante OmniCore instalado — 2026-12-15

## Resultado

Prueba real autorizada por Juan: **aprobada, 4/4 detalles visuales correctos**.
`gpt-6-luna`, mediante la suscripción ChatGPT y OAuth nativo, respondió desde la
instalación **0.1.1-rc.30**. No hubo inferencia local, uso de GPU local, API key,
proveedor simulado ni respuesta precargada.

Se ejercitó `TuiTurnHost.ImportAttachment` → `TuiTurnHost.ExecuteAsync` →
`OmniCliRuntime` → materialización del PNG → proveedor Responses/Codex real →
respuesta y diario durable. El ejecutable de comprobación referencia y carga
los ensamblados de la instalación personal; no usa los binarios del checkout.
No se realizó una prueba de clics, pegado o teclado físico de la ventana TUI.

## Imagen, consulta y respuesta

Imagen: [captura PNG de la TUI](../images/tui-conversation.png), 1680×960,
92 249 bytes; nombre de adjunto enviado: `capture.png`.
SHA-256: `6f4849c9fd168c7e7ca297e283cca3429a3f2049afa5dcd877f38e862b1cb08d`.
Es una captura rasterizada del renderizador de la TUI con contenido de ejemplo;
la imagen y la consulta se enviaron a un modelo real, sin mock de inferencia.

Consulta exacta, sin incluir ninguno de los cuatro valores esperados:

```text
Inspect only the attached screenshot, without using tools. Return a JSON object with four keys: class_name (the C# class shown), integer_value (the number assigned to Count), return_text (the string returned by Run), and heading (the bold section title immediately above the two bulleted method names). Read the actual image. Say null if a detail is unreadable. Do not create files.
```

Respuesta final real:

```json
{"class_name":"Scenarios","integer_value":42,"return_text":"Listo","heading":"Métodos principales"}
```

Los cuatro valores coinciden con la inspección visual de la imagen realizada
antes de la petición. Duración del turno: **7,05 segundos**; salida correcta,
un único paso de modelo y un `turn.completed`. Uso informado: 5 531 tokens de
entrada y 28 de salida; no se convierte ese uso en un coste monetario supuesto.

## Integridad y límites

- Conversación nueva en una carpeta vacía, fuera de los repositorios y las
  conversaciones activas; selección de modelo efímera en modo seguro para esa
  carpeta. No se cambió la política global del modelo ni otras selecciones.
- Se comprobó antes de ejecutar que el proveedor configurado era ChatGPT,
  familia `OpenAIResponses`, perfil `codex`, endpoint oficial
  `https://chatgpt.com/backend-api`, y que el perfil efectivo admitía imagen.
  No se seleccionó ni inició un motor local.
- El diario contiene un único `user_input.received` con un adjunto `image/png`;
  su hash y tamaño coinciden con los bytes enviados. `ExtractedTextSnapshot`
  es null: el Host no sustituyó los píxeles por texto obtenido mediante OCR.
- El paso durable identifica `ModelId=gpt-6-luna` y ruta `gpt-6-luna`. Se
  registraron `model_step.completed`, `assistant_message.recorded` y
  `turn.completed`. No hay eventos de llamadas a herramientas. La carpeta del
  proyecto permaneció vacía; las respuestas no se obtuvieron leyendo archivos.
- Sólo hubo un turno de inferencia, sin reenvíos manuales. La cuenta real se
  utilizó para la ejecución expresamente solicitada, no como fixture unitario.
- La prueba acredita esta imagen y esta ruta de `gpt-6-luna`. No certifica otros
  modelos, otros tipos de imagen, otras plataformas ni entrada manual por GUI.

Windows x64; .NET SDK 10.0.403 para compilar el probe temporal, net10.0;
compilación con cero errores y advertencias. Sin nuevos cambios de producto,
instalación, publicación o ejecución de CI remota durante esta prueba.

## Evidencia local

`%TEMP%/omni-luna-vision-live-20261215-121156/`: `request.json`, `live.log`,
`turn.log`, `turn-result.json`, `verified-result.json`, código del probe,
compilación y verificadores de sólo lectura. El resultado bruto de uso puede
contener metadatos privados de cuota; este documento no los reproduce.

Diario: `%LOCALAPPDATA%/OmniCore/workspaces/8742e60adeac8d5f/journal.db`.
Sólo se consultó ese diario de prueba en modo lectura para la verificación.
