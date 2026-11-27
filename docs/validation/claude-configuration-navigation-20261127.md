# Reparación del mantenimiento de Claude — 2026-11-27

Juan informó que el formulario impedía editar/guardar, se presentaba mal y no
capturaba correctamente las teclas. Se revisó el recorrido completo de teclado,
no sólo la asignación programática de texto a los controles.

## Corrección

- User-Agent y el mensaje propio del agente están visibles desde el inicio.
  Al editar una cuenta existente, el foco inicial está en User-Agent; el ID de
  conexión conserva su comportamiento de identificador existente no editable.
- Las opciones técnicas de OAuth siguen en una columna desplazable. Enter en
  su botón ahora las abre y enfoca el primer campo; antes el recorrido del
  formulario consumía Enter y avanzaba hacia Guardar sin desplegarlas.
- Enter avanza entre campos; Tab/Shift+Tab recorren; Shift+Enter inserta una
  línea en el editor; Tab no inserta caracteres dentro del texto multilínea.
- La ventana aprovecha la altura disponible, conserva el título y mantiene
  Guardar/Cancelar en el pie. Se acortan la introducción, ayuda e indicaciones
  en es/en/fr/it para dejar espacio a los campos.
- Un diagnóstico de validación de configuración identifica el campo, traduce
  la explicación y le devuelve el foco. Si es un campo técnico oculto, despliega
  sus opciones y lo desplaza a la vista. El borrador se conserva y un guardado
  inválido no altera el archivo del usuario.

No se cambian las reglas de validación, credenciales, endpoints, composición
del mensaje de sistema, identidad de transporte ni protocolo OAuth. Esta
reparación del formulario no resuelve el rechazo de generación documentado en
[el aislamiento del 429](anthropic-oauth-isolation-20261127.md).

## Comprobación local

Windows x64; .NET SDK 10.0.403. Datos/configuración de fixture aislados y ninguna
cuenta real, petición de inferencia o GPU utilizada por las pruebas.

`dotnet build OmniCore.slnx --no-restore --verbosity quiet`: aprobado con cero
advertencias y errores.

La primera pasada focal pasó 19 casos y falló cuatro capturas porque la nueva
introducción tapaba el título. Se corrigió la posición de esa introducción;
se conserva el primer resultado como evidencia y no se declara una pasada.

Después de recompilar, `dotnet test --project
tests/OmniCore.Tests/OmniCore.Tests.csproj --no-build --no-restore --filter
'FullyQualifiedName~Claude_empty_account_can_configure|FullyQualifiedName~Claude_setup_advanced_fields|FullyQualifiedName~Claude_agent_system_editor|FullyQualifiedName~Claude_form_accepts_typed_text|FullyQualifiedName~ClaudeAccountConfigurationTests|FullyQualifiedName~ClaudeOAuthLocalizationTests|FullyQualifiedName~LocaleCatalogCoverageTests'
--parallel none --output Normal --no-progress` pasó **56/56**, cero fallos y
omisiones.

El foco cubre los cuatro idiomas, terminales 80×25 y 120×40/110×35, teclas
inyectadas para escribir en los campos, Enter/Tab/Shift+Tab/Shift+Enter,
validación sin perder borrador, foco/desplazamiento del error y persistencia al
reabrir. Las capturas proceden del búfer real de Terminal.Gui con el driver de
pruebas; no acreditan por sí solas el teclado físico de Windows Terminal.

Evidencia:

- `%TEMP%/omni-claude-form-tests-20261127.log`: primer resultado, con fallos.
- `%TEMP%/omni-claude-form-build-fixed-20261127.log`: compilación final.
- `%TEMP%/omni-claude-form-tests-fixed-20261127.log`: 56 aprobadas.
- `%TEMP%/omni-claude-form-20261127/frames/`: SVG y texto de los frames.

Se abrió el ejecutable local corregido en una nueva ventana de Windows Terminal
con el perfil **OmniCore** ya existente: Consolas 12 pt (16 px a 96 DPI),
ClearType. El arranque de producción usa por defecto el controlador nativo
Windows, que evita la ambigüedad de entrada VT. No se modificó el perfil,
la mascota, el panel compacto, la instalación personal, Main remoto ni M9.
La aceptación manual del teclado físico sigue a cargo del usuario.

No se ejecutó suite completa, CI remota, push ni publicación de release.
