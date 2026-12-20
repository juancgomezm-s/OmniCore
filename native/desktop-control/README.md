# OmniDesktop Control para OmniCore

## Windows x64, 0.7.28

El workspace de Cargo compila dos ejecutables. El Host usa exclusivamente
`omnicore-desktop.exe` con el protocolo interno, el motor de permisos y
la skill incorporada. El conector opcional `omnidesktop-control.exe`
expone MCP por stdio para Codex y se registra sólo a petición del usuario.
En la CLI instalada usa `omni desktop codex install`, `status` o `remove`.
Los ejecutables se distribuyen juntos para que la ruta del conector se
mantenga durante las actualizaciones del paquete.

El adaptador MCP procede de OmniDesktop Control 0.7.28. La biblioteca
`mcp/engine` incluye por ruta los módulos idénticos de
`native/desktop-engine` (entrada, cancelación, UIA y referencias de grupos).
Las variantes de protocolo, captura adaptativa, disposición y observación
permanecen separadas. Al importar nuevas versiones, prueba ambos binarios con
`build.ps1` y verifica que estén presentes los dos hashes antes de publicar.
El OCR es opcional y requiere el runtime verificado que se describe abajo.

### Protocolo del Host

Adaptador de OmniCore para Windows x64 sobre `../desktop-engine`. Captura con WGC o GDI/PrintWindow,
accesibilidad mediante Microsoft UI Automation y entrada con SendInput. No utiliza
el ejecutable original, Python ni un servidor HTTP/MCP.

Construir primero con Rust estable y MSVC/Windows SDK:

```powershell
./native/desktop-control/build.ps1
dotnet build OmniCore.slnx
```

El script ejecuta los tests, compila con Cargo.lock y genera `desktop.sha256`.
Host integra ese hash como recurso del ensamblado. CLI incorpora el ejecutable, la skill y el runtime OCR cuando se ha preparado.
Después puede usarse `dotnet publish` o el empaquetado npm habitual. Un build sin
el ejecutable verificado no puede iniciar el componente. Requiere sesión Windows
interactiva; no es un servicio ni necesita puerto o token local.

Prueba de integración de desarrollo (requiere Python y Pillow únicamente para
el verificador): `python native/desktop-control/tests/verify.py <directorio-resultados>`.
Abre y opera exclusivamente una ventana WinForms propia y la cierra al terminar.
El componente distribuido y el Host no requieren Python.

El protocolo interno es JSON por líneas, peticiones de 64 KiB como máximo. El
proceso se crea sólo después de la autorización y dura durante la composición
del turno. Captura y UIA se ejecutan en hijos separados, terminados a los ocho
segundos. PNG: 40 megapíxeles/8 MiB; UIA: 500 elementos, profundidad 16, texto
acotado y contraseñas redactadas. La entrada exige observación reciente, identidad,
geometría y foco. No se reintenta una operación incierta. Al terminar se eliminan
las capturas temporales; Host conserva la imagen necesaria como artefacto sensible.

En OmniCore basta pedir, por ejemplo, «prueba la ventana de mi aplicación» o
«captura la pantalla». La skill se admite automáticamente para esa tarea y se
descarga al terminar su turno; un permiso pendiente conserva la activación para
reanudar. La herramienta no está en el catálogo inactivo ni se hereda a Lanes
delegadas. Las cargas manuales `/skills load desktop-control BuiltIn` siguen
disponibles como selección persistente; `/skills release desktop-control BuiltIn`
las retira. La activación automática conserva permisos, presupuestos y supresiones.

Mientras el helper está activo muestra un marco morado de 10 píxeles lógicos,
escalado según DPI alrededor de la ventana seleccionada. El aviso superior de
OmniDesktop permanece por encima de la aplicación, deja pasar la entrada del
agente y ofrece «Cancelar (Esc)» al usuario. Cancelar detiene
también la espera del modelo en ese turno y descarga su selección automática;
una selección manual permanece disponible para otro turno. Las entradas propias
retenidas se liberan antes de avisar al Host. Escape queda reservado al usuario.
El marco mantiene libre el interior de la ventana.

Las imágenes son exclusivamente de una ventana de aplicación seleccionada:
escritorio, barra de tareas y ventanas del propio helper se rechazan. PrintWindow
no incluye el marco ni el aviso; ambos también solicitan exclusión de captura
de Windows. El indicador desaparece al cancelar o cerrar el helper. La prueba
`python native/desktop-control/tests/verify_indicator.py <directorio-resultados>`
comprueba el indicador y su cancelación sin enviar Escape a otras aplicaciones.

Límites: PrintWindow puede devolver negro o contenido incompleto; captura y UIA
no son atómicos. No detectamos todos los cambios de contenido sin cambio de
geometría. No se eluden UIPI, pantallas protegidas ni reglas de foco de Windows.
La API de escritorio opera con la autoridad del usuario de Windows, fuera del
sandbox de procesos de proyectos. Sólo el backend fijo de Core tiene esa ruta;
la skill no concede permisos. Véase ADR-0064.


Desde 0.4.0, el motor nativo reside en `native/desktop-engine`. Este ejecutable
conserva su protocolo NDJSON, pin SHA-256, integración por skills y cancelación.
La biblioteca se compila dentro del ejecutable distribuido; no requiere Claude,
MCP ni rutas de fuentes en el equipo de destino. WGC es predeterminado y PrintWindow
se elige explícitamente. Se incorporan `image_scale`, `invoke`, `set_value`, texto
seleccionado, rueda horizontal y más alias de teclado. Véase el README del núcleo.

## Formularios y recortes en 0.7.22

Usa `get_window_state` con `find` para buscar un campo por nombre y tipo dentro
de `within`. La búsqueda devuelve los índices de la observación, puede esperar
un campo habilitado y marca resultados ambiguos o incompletos. `select_option`
selecciona una etiqueta exacta dentro de un ComboBox o List observado, incluso
fuera de vista cuando el proveedor UIA la expone. Verifica el valor después.

`execute_form` acepta hasta 48 campos con selectores, `value` u `option` y
lecturas finales verificadas. El Host conserva la autorización del lote, identidad
de ventana, cancelación y resultado parcial sin reintentos automáticos. El host
UIA persistente procesa las consultas selectivas y transfiere cambios incrementales
del árbol cuando hay una base válida. El transporte sigue siendo NDJSON.

Desde 0.7.24 las escrituras de un formulario comparten una observación, que se
renueva tras seleccionar una opción, esperar una dependencia o encontrar un control
distinto. Antes de cada escritura el motor vuelve a comprobar en vivo identidad,
posición, estado y foco. Sólo se resuelve otra vez una referencia rechazada antes
de actuar. Desde 0.7.25, el motor vuelve a resolver selectivamente el nombre y
el ámbito de las referencias reutilizadas antes de escribir. Si aparece un
homónimo, renueva la observación y detiene la escritura ambigua. Las acciones
individuales también observan el teclado y preservan la cancelación del banner.

En 0.7.27 cada entrada de `form` admite una referencia opcional, por ejemplo
`{"name":"Ciudad","control_type":"Edit","within_ref":{"name":"Envío","control_type":"Group"},"value":"Puebla"}`.
El nombre y tipo del grupo deben identificar un único contenedor visible,
habilitado y accesible desde la primera observación. El motor fija su proceso
y la ruta de identificadores UIA hasta la ventana durante esa llamada.
Comprueba en vivo el grupo y la unicidad del campo dentro de él al actuar.
Cada observación completa, incluidas las esperas y la lectura final, vuelve
a exigir un grupo único con esa identidad. Un cambio puede detener el lote
después de escrituras válidas. Revisa el progreso antes de continuar.
`within_ref` y `within` se excluyen. El modo sin referencias conserva su búsqueda
habitual. La respuesta omite la referencia en éxitos con nombre único.

En 0.7.26, los selectores tipados se comprueban en vivo con una búsqueda
limitada al tipo y una comparación de nombres normalizados. Las consultas
agrupan propiedades de hijos de ControlView. Los sondeos de una dependencia
son sólo indicios: una observación completa confirma siempre la condición y
la escritura reutilizada comprueba nuevamente la unicidad del selector.

Durante `execute_form` el observador de entrada cancela con una tecla ajena. El
ratón no cancela. Como Windows puede intercalar un movimiento ajeno entre el
movimiento y la pulsación propios, el observador retiene el ratón mientras dura un
clic, un arrastre o el selector de tareas (5 s como máximo) y descarta una pulsación
propia fuera del punto verificado. Si un clic activa otra ventana, se pide de nuevo
el primer plano tras un evento propio inerte y se continúa. La entrada firmada por
la capa de accesibilidad de Windows no se considera intervención humana.

`screenshot_region` recorta en píxeles físicos relativos a la ventana antes de
aplicar `image_scale`. Requiere `include_screenshot: true` y una ruta con visión.
El `screenshot_id` conserva el origen del recorte para mapear las coordenadas.

## Foco, menús y captura

Usa `activate_window` con la ventana descubierta y `fallback: "task_switcher"`
cuando la tarea autorice cambiar el foco. Se intenta la activación directa y,
si Windows la deniega, se usa Ctrl+Alt+Tab en la misma sesión. El selector
requiere un título único y confirma el HWND antes de devolver éxito. El permiso
de Host para `desktop.control` sigue siendo obligatorio.

La primera búsqueda usa accesibilidad. Para incluir el respaldo visual,
ejecuta `build.ps1 -OcrRuntime <carpeta ocr del paquete portátil 0.7.2>` o
configura `OMNICORE_DESKTOP_OCR_RUNTIME` al preparar una distribución Windows.
El script verifica los hashes y copia el runtime y sus licencias. El Host
habilita el OCR sólo si verifica los archivos instalados contra su manifiesto
integrado. La captura interna del selector se usa para elegir la tarjeta y
queda fuera del resultado de la herramienta.

`get_window_state` devuelve accesibilidad por defecto. Con `menu`, lee los
metadatos de una rama sin abrirla, acepta rutas con etiquetas repetidas y marca
resultados parciales. Para capturar una imagen pide `include_screenshot: true`;
OmniCore comprueba que la ruta del modelo acepte imágenes antes de la captura.
