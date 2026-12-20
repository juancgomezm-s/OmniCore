# OmniCore

### Agentes de IA para conversar, programar y operar ventanas con permisos explícitos.

[Validación local](docs/local-validation.md)

## Instalación directa desde GitHub

En **Windows x64**, el instalador PowerShell deja todo listo: detecta Node.js con
npm y el runtime .NET 10 x64; si faltan o no son compatibles, instala **Node.js LTS**
y **.NET Runtime 10** desde sus distribuciones oficiales verificadas. Reutiliza las
versiones compatibles y prepara el `PATH` de esta terminal. Windows puede pedir
autorización de administrador para instalar las dependencias.

El paquete ya está compilado e incluye OmniDesktop Control: no necesitas clonar el
repositorio, Git, el SDK de .NET ni Rust. Actualmente la entrega publicada es preview.

**PowerShell — un comando para instalar dependencias y OmniCore:**

```powershell
& ([scriptblock]::Create((Invoke-RestMethod 'https://raw.githubusercontent.com/juancgomezm-s/OmniCore/main/install.ps1'))) -Channel Preview
```

**npm — alternativa si ya tienes Node.js 20+ con npm y el runtime .NET 10 x64:**

```powershell
npm.cmd install --global --ignore-scripts https://github.com/juancgomezm-s/OmniCore/releases/download/v0.1.1-rc.32/omnicore-cli-0.1.1-rc.32-win-x64.tgz
```

Después puedes abrir la aplicación con **`omni.cmd`**, en la misma terminal.
El instalador PowerShell verifica hashes y firmas de las dependencias, las
attestations del paquete de OmniCore y guarda la carpeta del comando en el `PATH`
del usuario para los siguientes inicios. La alternativa npm usa el archivo de una
versión concreta y requiere las dependencias instaladas. Para elegir una versión o un destino en PowerShell, añade
`-Version 0.1.1-rc.32` o `-Prefix 'C:\Mis aplicaciones\OmniCore'` al primer comando.
El canal estable se selecciona con `-Channel Stable` cuando haya una release estable publicada.

**Para actualizar, sólo ejecuta:**

```powershell
omni update
```

Busca, descarga, verifica e instala la nueva versión y espera hasta confirmar el
resultado. El canal se elige automáticamente: una instalación preview sigue
preview; las demás usan stable, o preview si todavía no existen releases estables.
Se conservan la configuración personal y un respaldo de la instalación anterior.
Si tienes una versión antigua que muestra la ayuda al ejecutar `omni update`,
repite una vez el instalador PowerShell de arriba para incorporar este comando.
También puedes gestionar las actualizaciones desde **Ajustes → General → Actualizaciones**.

### OmniDesktop Control 0.7.28 y Codex en Windows x64

Desde la rc.31, el paquete incluye el componente nativo de OmniCore y un
conector MCP para Codex. Para instalar y registrar el conector en la misma
operación añade `-ConfigureCodex` al instalador PowerShell de Preview.
Por defecto la instalación y `omni update` dejan intacto el perfil de Codex.
Si ya tienes OmniCore, cierra las sesiones que estén usando el conector y
ejecuta `omni update`. Comprueba que se instaló la rc.31 o posterior antes
de usar los nuevos comandos de la CLI npm.

```powershell
omni desktop codex install
omni desktop codex status
```

Reinicia Codex y abre una sesión nueva. El registro usa `mcp --compact`
por stdio, respeta `CODEX_HOME` y guarda la habilidad en español en
`%USERPROFILE%\.agents\skills\omnidesktop-control`. Si ya usabas el
instalador independiente, conserva esa conexión o retírala desde su carpeta
antes de cambiar de proveedor. El registro evita sobrescribir entradas ajenas.
Para desconectar el adaptador instalado por OmniCore, ejecuta
`omni desktop codex remove` antes de desinstalar el paquete o cambiar de prefijo.
El runtime opcional de OCR se distribuye por separado del paquete Preview.
OmniCore sigue utilizando su propio motor de permisos y su skill nativa.

OmniCore es un runtime **local-first en C#/.NET 10** para trabajar sobre repositorios con modelos locales o de frontera. Su primer cliente es el CLI `omni`; Protocol y Client también están preparados para consumidores como OmniCoder.

Permite conversar con un modelo, explorar un proyecto, planificar cambios, editar varios archivos, ejecutar validaciones y retomar el trabajo después de una interrupción. En Windows incluye OmniDesktop Control para observar y operar una ventana elegida. La conversación conserva su historial, contexto y evidencia al cambiar de modelo.

[Primeros pasos](#primeros-pasos) · [Funciones disponibles](#funciones-disponibles) · [Panel lateral](#panel-lateral-de-sesión) · [Simplicidad y contexto](#simplicidad-y-contexto) · [Compatibilidad y validación](#compatibilidad-y-validación) · [Documentación](#documentación)

![Renderizado real de la TUI de OmniCore en una conversación de prueba, con respuesta y código.](docs/images/tui-conversation.png)

*Captura exportada del driver real de Terminal.Gui (140 × 40 celdas). El contenido procede de un fixture determinista; no es una conversación con un modelo.*

![Renderizado real del menú de preferencias de OmniCore.](docs/images/tui-preferences.png)

*Captura exportada del driver real de Terminal.Gui (120 × 35 celdas), también con datos de prueba y sin conexión a proveedores.*

## Funciones disponibles

### Empezar un proyecto y retomar una conversación

Ejecuta `omni` en la carpeta del proyecto. La TUI pide elegir **Nueva conversación**,
**Retomar existente** o **Continuar la última**. Una carpeta puede contener varias
conversaciones; `F6` permite buscarlas por título o ID. Cancelar conserva el borrador
sin enviar un mensaje. El historial y los permisos permanecen asociados a su Session.

Si un cierre anterior dejó un turno incompleto, puedes crear o retomar otra
conversación conservando ese historial pendiente. El cambio se bloquea mientras
hay ejecución real o la conversación pendiente pertenece a otra instancia.
[Validación de recuperación](docs/validation/conversation-recovery-navigation-20261220.md).

`omni inicializar` desde la terminal o `/inicializar` en la TUI reúne instrucciones,
README, manifiestos y memorias Markdown locales para generar el bloque gestionado de
`agents.md`. Puedes revisar las fuentes y sus hashes; se conserva el texto manual.
Repetirlo sin cambios no reescribe el archivo. El descubrimiento es local y acotado,
excluye secretos y enlaces y no consume un modelo.
[Inicialización](docs/project-initialization.md) · [Conversaciones](docs/validation/session-opening-20261030.md).

### Elegir modelo y controlar cómo trabaja

`F3` abre el selector y `F4` los ajustes. OpenRouter presenta los modelos agrupados,
prioriza los gratuitos y resume contexto y costo de entrada/salida por millón de
tokens. La administración del catálogo permite decidir cuáles aparecen al elegir.
Puedes usar modelos locales, tu suscripción ChatGPT o proveedores API configurados.
Disponibilidad, capacidades y cuotas dependen de cada ruta y cuenta.

**Visión en ChatGPT:** al actualizar el catálogo, OmniCore conserva las modalidades
anunciadas por tu cuenta y las aplica al perfil del modelo, a los adjuntos de
imagen y a `media.read` cuando el arnés admite herramientas nativas. Luna se
reconoce con texto e imágenes cuando así lo anuncia el servicio; la capacidad no
se deduce del nombre del modelo. Una declaración explícita de `inputModalities`
en tu configuración tiene prioridad. Tras actualizar desde una versión anterior,
ejecuta `omni model refresh` antes de iniciar el siguiente turno.
Ver imágenes no habilita su generación ni concede permisos adicionales.
[Validación de la detección](docs/validation/chatgpt-vision-discovery-20261214.md).

Para un motor local, abre **F4 → Motores locales**, añade su dirección y guarda.
OmniCore consulta automáticamente la API de modelos del servidor y los incorpora
a **F3**, con sus IDs reales y el contexto que anuncian. No necesitas escribir
rutas GGUF ni editar archivos de configuración. Funciona con servidores que
ofrecen la API compatible con OpenAI, incluido llama.cpp/OmniLlama.
Si el motor está apagado, la configuración queda guardada: enciéndelo y pulsa
**Descubrir modelos**. Un motor administrado se descubre después de su inicio
explícito. La consulta no genera texto, no cambia tu modelo seleccionado ni sus permisos.

- `F1` o `/modo`: elegir PLAN, ACT u ORQ.
- `Ctrl+F1` o `/permiso`: revisar el nivel de ejecución permitido.
- `/esfuerzo` (`/effort`): elegir un esfuerzo compatible con el modelo.
- `/pensamiento` (`/think`): ajustar la presentación del razonamiento disponible.

Esfuerzo, visibilidad del razonamiento y permisos son controles independientes.
Para actualizar los niveles de un modelo de ChatGPT ya registrado, abre
**F3** y actualiza el catálogo de ChatGPT. Al seleccionar un modelo que declara niveles
de esfuerzo, aparece un selector compacto con esos niveles y **Usar predeterminado**.
Si no declara niveles, el cambio vuelve directamente al chat.
La selección explícita autoriza esa ruta de proveedor para la conversación actual;
el siguiente envío no vuelve a pedir confirmar el mismo cambio.
Para modificar el esfuerzo manualmente, abre `/esfuerzo`: las flechas recorren los niveles y Enter lleva a **Aplicar**.
En `/think`, Enter sobre **Mostrar** u **Ocultar** también lleva a **Aplicar**;
Esc descarta el cambio.
Cambiar de modelo conserva la conversación; una selección incompatible se valida
antes de invocar al proveedor. El costo y la cuota desconocidos se muestran como
tales, sin convertirlos en cero ni en un cargo estimado de suscripción.

### Explorar, editar y comprobar código

El agente puede buscar texto, leer archivos por páginas y proponer cambios en el
workspace autorizado. El parche múltiple prepara un preview con versiones de cada
archivo y aplica sólo el conjunto autorizado. Los gates ejecutan comandos de
validación configurados y registran su resultado; una respuesta del modelo no
sustituye un test ejecutado.

`/undo` permite revisar y confirmar una compensación de efectos registrados. Verifica
versiones y cambios posteriores antes de restaurar. La navegación de código y los
diagnósticos mediante LSP usan un servidor que el usuario configura; no se instala
un servidor de lenguaje automáticamente.

ORQ ofrece workflows Explore → Implement → Verify, hijos con tareas acotadas,
worktrees propios, seguimiento, cancelación y aceptación de resultados. Publicar un
resultado al workspace padre es una acción controlada distinta de devolverlo.
El panel permite inspeccionar capacidad, esperas, herramientas, evidencias y cambios.

### Mantener contexto y memoria

La conversación puede resumir historial antiguo, conservar checkpoints y recuperar
el trabajo sin repetir automáticamente un efecto incierto. El panel distingue el
contexto de la última solicitud del consumo acumulado de la sesión.

`/memory session|project|workspace|global` administra memorias por alcance: consultar,
proponer, revisar candidatos, promover, rechazar y olvidar. La memoria global exige
confirmación; una memoria no concede permisos ni sustituye una instrucción humana.
Los detalles de procedencia permiten saber de dónde llegó una contribución.

### Usar skills, extensiones y MCP

Las skills descubiertas aparecen en ayuda y autocompletado incluso antes de abrir
una conversación. `/skill-<id>` y las menciones humanas inequívocas permiten
seleccionarlas; las colisiones se muestran para elegir la identidad correcta.
Se admiten fuentes integradas, del usuario, proyecto, workspace y Session, además
de formatos portables compatibles. La activación respeta confianza, consentimiento
y límites; no ejecuta scripts ni hooks por el simple descubrimiento.
[Invocación y rutas](docs/skills-human-invocation.md).

Los conectores MCP y las extensiones aportan herramientas mediante el mismo control
de permisos y límites del Host. El panel de sesión muestra conectores en uso.
Configura conexiones locales y HTTP desde **Ajustes → Extensiones y habilidades →
Servidores MCP** o `/mcp`: añadir, editar, credenciales, autorización y eliminación.
[Configuración de servidores MCP](docs/mcp-configuration.md).
OmniDesktop Control está integrado como componente nativo de Core; su uso no exige
registrar un MCP externo. [Control de escritorio](#omnidesktop-control-en-windows).

### Trabajar desde el teclado y conservar la interfaz

`Ctrl+P` abre la paleta global. Los keybindings configurables, la búsqueda y los
comandos ejecutan las mismas acciones del cliente. `F2` muestra el panel lateral;
`/compacto guardar` conserva su densidad compacta. La mascota y sus preferencias
persisten entre actualizaciones.

`omni` abre en la terminal actual. Windows Terminal puede usar **Consolas 16 px
lógicos (12 pt), ClearType** y el panel compacto; la aplicación respeta el perfil
de la terminal. Abrir otra pestaña/ventana requiere una elección explícita.
La interfaz propia dispone de español, inglés, francés e italiano.

### Actualizar y verificar la entrega

En Windows x64, las actualizaciones de GitHub Releases verifican paquete, manifest,
SHA-256 y attestations. Puedes revisar la oferta, aplicar al salir o en el próximo
inicio y revertir a un respaldo verificado. Se conservan configuración, historial,
memorias y mascota. Main sigue siendo el canal de desarrollo; las releases preview
conservan su canal y no se promueven silenciosamente a estable.

La cualificación quick/full, la calibración y la batería agentic tienen resultados
separados. La [batería de once escenarios](docs/validation/m10-agentic-20261030.md)
registró **Core 11/11 y Pi 10/11** con la misma entrada y modelo declarado: Pi fue
más rápido en esa muestra; Core se recuperó del 503 provocado. Es una muestra por
caso, no una clasificación estadística ni una factura de suscripción.

### Un mismo núcleo, distintos clientes

- **TUI:** conversación interactiva en terminal, panel lateral, selección de modelos, comandos y aprobaciones.
- **Plain:** salida legible para terminales sencillos y flujos no interactivos.
- **JSON/NDJSON:** eventos y outcomes estructurados para automatización.
- **OmniCoder:** consumidor de Protocol y Client, con Host separado, stdio, leases, receipts y reconexión; la aceptación de cada consumidor se documenta por separado.

Los clientes dibujan la experiencia. El Core decide estado, permisos, budgets y evidencia. Credenciales y consultas autenticadas no pertenecen al renderer.

## Panel lateral de sesión

`/compacto` permite probar un panel lateral con menos espacios internos; `/compacto guardar` conserva la elección y `/compacto cancelar` la revierte. El chat principal conserva su diseño.

En Windows, `omni` y `omni tui` permanecen en la terminal actual. El perfil
OmniCore de Windows Terminal permite Consolas 16 px lógicos y ClearType; no es
necesario abrir otra ventana para iniciar. Los perfiles ajenos se conservan.
[Preferencias y respaldo](docs/validation/m10-startup-installed-20261030.md).

El panel reúne el estado del trabajo junto a la conversación. Su propósito es permitir
entender qué está ejecutándose, qué contexto recibió el modelo y qué resultados están
respaldados por evidencia, sin tener que reconstruirlo leyendo todo el chat.

![Panel lateral real de OmniCore con sesión, plan, agentes, contexto y consumo.](docs/images/tui-sidebar.png)

*Frame exportado del driver de Terminal.Gui a 120 × 35 celdas. Modelo, plan y consumo
son datos deterministas de prueba; los estados sin medición se muestran explícitamente.*

| Área | Información y acciones disponibles |
|---|---|
| **Sesión** | Título, modelo, modo, conectores MCP en uso y estado del Run activo. |
| **Plan** | Jerarquía de tareas, revisión, estado y progreso; navegar entre elementos no ejecuta una tarea. |
| **Contexto** | Snapshot de la última solicitud, categorías, conteo y procedencia. Se distingue de los tokens acumulados de la sesión. |
| **Consumo** | Tokens y costo registrados, con valores medidos, estimados o desconocidos identificados. Las cuotas aparecen cuando el proveedor las informa. |
| **Agentes y caminos de ejecución** | Tareas, delegaciones, capacidad, espera, supervisión y resultados. El inspector permite consultar detalle e historial; un resultado devuelto conserva su estado de revisión. |
| **Archivos y efectos** | Cambios registrados por la sesión y su atribución. El diff usa preimagen/postimagen conservadas, para no mezclar cambios posteriores de otra persona o proceso. |
| **Diagnóstico** | Información disponible para detectar errores, recuperación y datos incompletos. |

`F2` muestra u oculta el panel. Cada categoría presenta un resumen con **Más…**
para desplegar sus detalles y **Menos** para contraerlos de forma independiente.
Los enlaces funcionan con clic y con Enter al enfocarlos. Las categorías se
recorren en el mismo panel desplazable, también en ventanas estrechas.
En **General → Panel lateral y widgets** se configuran visibilidad, tamaño y
prioridad; las preferencias indican su alcance y origen. El foco y la selección
se conservan durante cambios de tamaño.

Memoria multiscoped, búsqueda y acciones de integración utilizan los mismos
servicios del Host. El panel presenta su estado y evidencia sin ampliar permisos.

## Cómo funciona

![Arquitectura: clientes, commands y eventos, runtime, proveedores, herramientas autorizadas, journal, artifacts y telemetría separada.](docs/images/runtime-map.png)

*Mapa de responsabilidades entre clientes, runtime, proveedores y herramientas; cada consumidor conserva su aceptación propia.*

Una solicitud se convierte en un **Turn** dentro de una Session y un **Run**. El modelo recibe una proyección acotada del contexto y puede responder o solicitar herramientas. Cada herramienta pasa por validación, preparación y autorización antes de producir efectos. El estado relevante se registra para inspeccionarlo y reconstruirlo.

| Concepto | Qué significa |
|---|---|
| **Session / Run** | La sesión identifica la conversación; el Run conserva el trabajo activo hasta superar sus gates. |
| **Turn / ModelStep** | Una intención lógica puede necesitar varias llamadas al modelo. Suspender por una aprobación no debe perder pasos, contexto ni consumo. |
| **Task / Lane / AgentExecution** | Trabajo, camino de ejecución e instancia concreta. Scheduler con lectores paralelos y escritoras serializadas en un Host compartido. |
| **ModelRoute / AgentProfile** | Cómo acceder al modelo y qué capacidades/política efectiva aplicar, sin permisos inventados por el modelo. |
| **Journal / Artifacts** | Eventos canónicos append-only para el estado; contenido inmutable identificado por hash para respuestas, contexto y evidencias. |
| **Completion Gates** | Condiciones verificables: «el modelo terminó» y «el trabajo está validado» son cosas diferentes. |

### Modos y autoridad

**PLAN, ACT y ORQ los elige el usuario.** El esfuerzo de razonamiento no cambia el modo, no habilita herramientas y no autoriza gasto por sí solo.

UltraCode es un preset de esfuerzo del producto, no un cuarto modo ni un modelo. Sólo una autorización explícita y durable permite transiciones de política acotadas. Consulte [las decisiones de modos y UltraCode](docs/adr/README.md) y [su contrato efectivo](docs/architecture/mode-proposals.md).

### Local-first no implica que todo sea gratuito

Se distinguen rutas locales, cuota incluida, facturación monetaria y condiciones desconocidas. Una credencial no equivale a autorización para gastar. Cuotas y créditos sólo se muestran cuando la fuente los informa: desconocido no es cero y saldo de cuenta no equivale al límite de una clave.

Las cuotas propias de tokens y costo son opcionales. Se aplican cuando el usuario
las declara; la sesión no recibe un presupuesto monetario arbitrario al abrirse.
El catálogo admite una **salida máxima opcional**: dejar el campo vacío elimina el
límite solicitado, y cada ruta informa qué controles de generación soporta.

### Controles del harness por modelo

Cada modelo tiene una política operativa que limita sus capacidades. Las categorías
de lectura, parches, edición acotada y agente completo sirven como punto de partida;
la elección se guarda por identidad configurada de proveedor/modelo, sin deducir
autoridad del nombre comercial o del tamaño del modelo.

Desde **Modelos y ejecución → Modelos y políticas**, los controles del perfil permiten
restringir herramientas básicas y avanzadas, coordinación, archivos y líneas por
turno, proporción de reescritura, lectura previa, versión y validación posterior.
Así, un modelo destinado a parches puede mantener acceso a lectura y búsqueda mientras
se rechazan reemplazos completos o mutaciones que superen su alcance.

Los límites de pasos, llamadas a herramientas y tiempo por generación permiten cortar
ciclos sin progreso. La cancelación por tiempo se muestra como una interrupción;
la configuración de razonamiento usa las capacidades que ofrece el proveedor.
Estos controles se aplican tanto al catálogo visible como a la ejecución de una llamada.

## Simplicidad y contexto

Un harness no necesita ocupar gran parte de la ventana antes de empezar a trabajar.
Mantener las instrucciones y el catálogo de herramientas acotados deja más espacio
para el código, las evidencias y la conversación. La simplicidad reduce ese costo
fijo; no implica quitar controles de seguridad ni ofrecer menos autoridad de forma
oculta. Los perfiles de OmniCore hacen explícito qué herramientas se ofrecen.

Capturamos la primera solicitud de los cinco harnesses instalados contra un servidor
HTTP de prueba local, con el mismo proyecto nuevo y la misma pregunta. El conteo
usa `o200k_base`, excluye la pregunta original y normaliza los bloques de texto:
es contexto de referencia, **no consumo facturado ni una prueba de calidad**.

| Harness / perfil | Herramientas ofrecidas | Contexto inicial inyectado, tokens de referencia |
|---|---:|---:|
| OmniCore · Observación | 6 | 1.161 |
| OmniCore · Parches | 7 | 1.215 |
| OmniCore · Programación acotada | 10 | 1.455 |
| OmniCore · Agente completo | 12 | 1.641 |
| Pi 1.1.0 · Base | 4 | 1.385 |
| OpenCode 1.18.35 · Build | 10 | 6.916 |
| OpenCode 1.18.35 · Plan | 10 | 7.213 |
| Codex CLI 0.153.4 · Base, read-only | 11 | 10.245 |
| Claude Code 2.1.296 · Base, manual | 22 | 14.805 |

En esta captura, los perfiles de OmniCore inyectan **entre un 76,3 % y un 83,2 %
menos contexto fijo que OpenCode Build**. Pi también ilustra la ganancia de un
catálogo pequeño: su configuración base usa aproximadamente un **80,0 % menos**
que OpenCode Build. OmniCore no es el menor en todos los casos: Pi usa menos que
sus perfiles de programación acotada y agente completo. Frente a las solicitudes
capturadas de Codex CLI y Claude Code, la reducción de OmniCore es de **84,0–88,7 %**
y **88,9–92,2 %**, respectivamente.

Los conjuntos de herramientas y sus contratos no son equivalentes. Estas cifras
no prueban mayor capacidad, mejor respuesta, más velocidad ni el mismo ahorro
en factura. Historial, skills, instrucciones propias, rutas y versiones cambian
el resultado; la captura no utiliza cuentas ni inferencia real. La fila de Codex
mide el CLI aislado, **no ChatGPT web ni esta conversación en la app de Codex**.
Los catálogos namespace dentro de `input.additional_tools` se incluyen: las 11
funciones declaradas no significan que haya sólo 11 operaciones accesibles por `exec`.

[Tabla HTML completa de herramientas y contexto](docs/reports/harness-tools-20261011.html#contexto-inicial)
· [Método, versiones, hashes y reproducción](docs/validation/initial-context-20261013.md)
· [Datos de las nueve capturas](docs/validation/assets/initial-context-20261013.json).

## Compatibilidad y validación

El [ejecutor local](docs/local-validation.md) comprueba el runtime en la plataforma
donde se ejecuta. OmniDesktop Control
requiere Windows x64 y una sesión interactiva. Las capacidades disponibles dependen
del sistema, el proveedor y la configuración; la [documentación de arquitectura](docs/architecture/arquitectura.md)
y las evidencias enlazadas detallan sus límites. Las pruebas con fixtures se distinguen
de llamadas autenticadas reales.

### Modelos y proveedores

| Conexión | Implementación | Validación documentada |
|---|---|---|
| **ChatGPT por suscripción** | Login y Responses con perfil Codex | Quick autenticada real de la ruta documentada. |
| **Local / llama.cpp** | Chat compatible, configuración y supervisión de host local | Quick real de Qwen en la configuración documentada; no cualifica automáticamente cualquier modelo local. |
| **OpenAI Responses API** | Adapter nativo | Fixtures; aceptación con API de pago no acreditada. |
| **Anthropic Messages** | Adapter nativo y semántica del proveedor | Fixtures; aceptación autenticada de API pendiente. |
| **OpenRouter** | Conexiones User, catálogo/registro de modelos, adapter compatible y créditos en CLI/TUI | Funcionamiento y catálogo de modelos [validados en Windows](docs/validation/m8-windows-user-acceptance-20261029.md). No se atribuyen nuevas mediciones de créditos a esta aceptación. |

Disponibilidad y cuotas dependen de la cuenta y del proveedor en el momento de la consulta. No hay una lista universal de modelos garantizados para todos los usuarios.

## OmniDesktop Control en Windows

La skill `desktop-control` se carga automáticamente al pedir una prueba o control
de una ventana y libera su selección automática al terminar. Captura WGC/PrintWindow,
UI Automation, teclado y ratón usan el núcleo Rust incluido con OmniCore. El marco
morado y el aviso superior con Cancelar/Escape indican actividad y detienen el turno; la skill
conserva los permisos existentes. Las capturas contienen sólo la ventana elegida.

Puedes invocarla con `/skill-desktop-control`. Los modelos de solo texto pueden
usar accesibilidad, inventariar menús sin abrirlos y operar la ventana con los
permisos del turno. Para recibir una captura como imagen, el modelo debe admitir
entrada de imágenes y herramientas nativas en la ruta seleccionada. En un modelo
configurado manualmente, declara `inputModalities: [text, image]` en `models.yaml`
si el servidor confirma que acepta imágenes.

Desde 0.7.24, `execute_form` comparte una observación entre las escrituras de un
formulario y comprueba cada control en vivo antes de escribirlo. Mover el ratón,
hacer clic o usar la rueda mientras trabaja no lo cancela; si un clic activa otra
ventana, recupera el foco y continúa. Una tecla o Cancelar lo detienen.

En 0.7.23 el aviso de actividad se mantiene al frente y el marco de 10 píxeles
lógicos escala con el DPI. La entrada del agente atraviesa el aviso y el usuario
conserva Cancelar y Escape.

Desde la versión 0.7.22, `execute_form` permite completar y verificar hasta 48 campos
en una llamada, con esperas condicionadas y UIA persistente incremental. `find` acota la búsqueda de un campo al grupo del
formulario y puede esperar a que el campo se habilite. `select_option` busca la
etiqueta exacta dentro de la lista observada. Las rutas con visión también pueden
recibir un recorte en píxeles físicos de la ventana, a resolución original o reducida.

Los paquetes Windows ya incluyen el ejecutable. Para compilar desde fuentes se
requieren Rust estable (CI: 1.99.1), MSVC y Windows SDK: ejecuta
`./native/desktop-control/build.ps1` antes de publicar con .NET. `npm run install:cli`
y la preparación de releases Windows lo construyen y verifican automáticamente.
[Arquitectura](docs/adr/0064-skill-gated-native-desktop.md) y
[validación de integración](docs/validation/desktop-main-integration-20261030.md).
El consumidor independiente **OmniDesktop Control** para Claude se distribuye como
otra aplicación MCP; no se instala ni se registra desde OmniCore.

## Primeros pasos

### Requisitos

Para compilar se requiere el **SDK de .NET 10**, Git y Node.js 24 para el SDK de extensiones. Protocol, Client y Sandbox también tienen como destino .NET 8. En Windows, construir el componente desktop requiere Rust estable, MSVC y Windows SDK; los paquetes precompilados ya incluyen ese componente. La ejecución del paquete npm usa Node.js 20+ y el runtime .NET 10.

### Compilación y pruebas

```powershell
git clone https://github.com/juancgomezm-s/OmniCore.git
cd OmniCore
npm ci --prefix sdk/extensions --ignore-scripts
npm test --prefix sdk/extensions
# Windows, para incluir el desktop nativo:
# .\native\desktop-control\build.ps1
dotnet build OmniCore.slnx
dotnet test --solution OmniCore.slnx
```

### Instalación de desarrollo desde un clon (Windows)

Las pruebas del host de extensiones ejecutables requieren Node LTS 22+ y el SDK
TypeScript compilado con los pasos anteriores. La aplicación y los paquetes
declarativos no adquieren esa dependencia al compilarse con .NET.

Esta instalación de desarrollo compila el checkout elegido y registra `omni`
con npm. Requiere Git, **Node.js 20 o posterior con npm** y el **SDK de .NET
10.0.401**, o una banda posterior de .NET 10 admitida por `global.json`.
El SDK incluye el runtime necesario para ejecutar la aplicación.

Desde el repositorio clonado en el paso anterior, en PowerShell:

```powershell
.\scripts\install.ps1
omni.cmd --help
omni
```

Utiliza el prefijo global de npm ya configurado. Para elegir otra carpeta:
`.\scripts\install.ps1 -Prefix "$env:LOCALAPPDATA\OmniCore-cli"`; agrega esa
carpeta al `PATH` del usuario. No es necesario cambiar la política de scripts
de npm ni publicar el paquete en el registro.

### Instalar en Linux / Debian / WSL

Dentro de Linux deben estar disponibles **Git, Bash, Node.js 20+ con npm y
el SDK de .NET 10** indicado arriba. Son instalaciones de Linux; tener las
herramientas solamente en Windows no basta. Comprueba `node --version`,
`npm --version` y `dotnet --info` en esa terminal. Instrucciones oficiales:
[Node.js](https://nodejs.org/en/download) y
[.NET para Debian](https://learn.microsoft.com/dotnet/core/install/linux-debian).
En WSL, utiliza una terminal interactiva como Windows Terminal.
Si instalaste el SDK manualmente en `~/.dotnet`, agrega antes
`export DOTNET_ROOT="$HOME/.dotnet"` y
`export PATH="$DOTNET_ROOT:$PATH"` a la sesión y a `~/.profile`.

La candidata Linux añade aislamiento Strong con `bubblewrap` y un kernel con
Landlock, y credenciales mediante `libsecret-1-0` y un Secret Service desbloqueado
(por ejemplo `gnome-keyring`). Al construir desde fuente necesita también un
compilador C, incluido en `build-essential`. Sin esos componentes, las operaciones
que los requieren fallan explícitamente. La [validación y los límites de esta
candidata](docs/validation/m1-m8-closure-20261029.md) se acreditan por revisión.

```bash
git clone https://github.com/juancgomezm-s/OmniCore.git
cd OmniCore
bash scripts/install.sh
export PATH="$HOME/.local/bin:$PATH"
omni --help
omni
```

Instala en `~/.local`, sin `sudo`; conserva la línea de `PATH` en `~/.profile`
si todavía no la tienes. Puedes elegir otro destino con
`bash scripts/install.sh --prefix "$HOME/aplicaciones/omnicore"` y agregar
su subcarpeta `bin` al `PATH`. Conserva también `dotnet` en el `PATH`:
esta distribución npm necesita el **runtime .NET 10** al ejecutarse.

### Actualizar la aplicación instalada

Si instalaste directamente desde GitHub, usa los comandos `omni update` descritos
más abajo o repite el instalador del inicio; cierra OmniCore antes de reinstalar.
El clon sólo es necesario para el siguiente recorrido de desarrollo.

Cierra las instancias de OmniCore que usan la instalación que vas a actualizar.
En un clon limpio de la rama `main` del repositorio oficial, puedes descargar e
instalar la revisión actual de GitHub con un solo paso:

```powershell
.\scripts\install.ps1 -FromGitHub
omni.cmd --help
```

En Linux usa `bash scripts/install.sh --from-github` y comprueba con
`omni --help`. Esta opción comprueba la rama, el remoto oficial y la ausencia de
cambios locales; descarga Main, avanza únicamente mediante fast-forward y muestra
el SHA exacto que va a instalar. Si encuentra archivos modificados/sin seguimiento,
commits locales sin publicar, otra rama, divergencia o un fallo de descarga, se
detiene antes de instalar. Conserva tu trabajo mediante Git antes de reintentarlo;
no hace reset, stash ni cambia de rama automáticamente.

Si tu clon todavía no incluye `-FromGitHub` / `--from-github`, descarga primero
esta mejora con `git pull --ff-only` desde Main. Si ese comando falla, resuelve el
estado del clon antes de ejecutar el instalador. También puedes seguir usando el
recorrido manual: `git pull --ff-only` y luego el instalador sin esa opción.

Si elegiste un prefijo,
reutiliza el mismo al actualizar. El instalador compila y verifica el arranque
antes de pedir a npm que reemplace el paquete. Si la compilación, comprobación
o creación del paquete falla, no inicia la sustitución. Propaga cualquier error
de npm; una instalación fallida no se acredita como actualización correcta.
Muestra la ruta del `.tgz` preparado, que se conserva para reinstalarlo con
`npm install --global --ignore-scripts <ruta-al-tgz>` (y el mismo `--prefix`,
si corresponde). Este archivo ya contiene la CLI compilada.

Sin la opción de GitHub, los scripts instalan el contenido del checkout actual.
Ninguna modalidad modifica cuentas, preferencias, sesiones o workspaces. `main` es el canal de
desarrollo. Para fijar una revisión, usa `git checkout <SHA>` antes de instalar;
no se presenta como una release estable. El servicio de actualización desde
GitHub Releases está cableado para Windows x64: `omni update` completa la
actualización sin parámetros adicionales. Para diagnóstico se mantienen
`omni update check`, `omni update status` y `omni update rollback --yes`.
Aplicar o revertir reemplaza el paquete mediante npm después de salir la CLI;
cierra otras instancias de OmniCore antes de hacerlo. La consulta no instala nada.
El comando simple selecciona el canal automáticamente; la consulta avanzada
mantiene `stable` por defecto y permite `--channel preview`.
La descarga y su manifest deben superar SHA256 y attestations del repositorio,
workflow y commit autorizado. El canal preview ya tiene una primera release
firmada; stable sólo ofrece versiones estables publicadas y puede no tener ninguna. Antes del reemplazo
se muestra un comando de recuperación PowerShell que conserva el helper fuera
del paquete: permite restaurar el respaldo verificado sin red si `omni` deja de
arrancar. Guarda ese comando; requiere confirmación explícita y rechaza procesos activos. Alcance y evidencia
en la [documentación de actualizaciones](docs/plans/github-updates.md).

**Actualización al iniciar (Windows x64):** el arranque npm de una
release Windows x64 puede comprobar y descargar en segundo plano. En
**Ajustes → General → Actualizaciones** se elige canal y descarga automática.
Cuando aparece **Actualización lista**, puedes **Instalar y reiniciar ahora**
o aplicar **En el próximo inicio**. El reinicio conserva la conversación y
se aplaza si hay trabajo o borradores pendientes. La terminal actual y el canal
estable se conservan. [Alcance y pruebas](docs/plans/m10-startup-updates-20261030.md).

La TUI incorpora la paleta global (**Ctrl+P**), modo (**F1**, `/modo`), permisos
(**Ctrl+F1**, `/permiso`) y `/undo` con revisión previa y confirmación humana.
`omni model qualify <modelo> --suite full` ejecuta llamadas reales y fixtures de
código desechables; `omni model calibration <modelo>` consulta evidencia sin llamar
al proveedor. [Alcance y validación funcional](docs/plans/m10-closure-20261030.md).

Ejecuta `omni` desde la carpeta del proyecto para abrir la interfaz integrada
con categorías laterales de preferencias. También está disponible `omni tui`.
Sin argumentos necesita una terminal interactiva; para scripts, utiliza un
subcomando explícito, como `omni sim --json`.

### Configurar OpenRouter

En la TUI abre **F4 → Cuentas y conexiones → OpenRouter…**. El formulario
muestra directamente el campo de clave; **Guardar** la almacena en las credenciales
protegidas del usuario. **Probar** consulta su validez;
**Descubrir modelos** abre el catálogo, cuyo refresh se solicita explícitamente.
Registra sólo los modelos elegidos y luego selecciónalos mediante el selector
de modelos habitual. **Consultar créditos…** muestra los límites de clave y el saldo
disponible, con actualización explícita. Cada proveedor API abre su formulario dentro
de Preferencias, sin volver a seleccionarlo. `/openrouter`, `/login` y sus variantes
no se ofrecen en los comandos de la TUI. La lista muestra una sola grafía en el idioma de la interfaz;
Los identificadores canónicos se conservan para la CLI de automatización.

También puedes configurar la conexión por CLI:

```powershell
omni /openrouter connect
omni /openrouter status
```

La primera orden solicita la clave con entrada oculta; no la agregues a los
argumentos. Usa el ID mostrado en `status` con `test`, `refresh`, `catalog`,
`register`, `credits` o `disconnect`; la ayuda de `/openrouter` muestra la sintaxis.
Consultar conexión, catálogo y créditos no genera respuestas de modelos. El
límite/uso de una clave y el saldo de cuenta se muestran por separado; un dato
no disponible no se convierte en cero.

### Elegir herramientas alternativas

**F4 → Herramientas y seguridad → Herramientas alternativas…** permite preferir
una herramienta aportada por una extensión. Es opcional: sin preferencias se usan las
herramientas habituales. La pantalla ofrece las opciones del catálogo y describe
la herramienta de la lista que estás recorriendo.

Elige la herramienta que quieres sustituir, elige qué usar en su lugar y pulsa
**Añadir preferencia**. **Guardar cambios** aplica las preferencias; **Volver**
descarta las modificaciones pendientes. **Quitar preferencia** recupera el
comportamiento habitual al guardar. Si el catálogo no contiene alternativas
compatibles, la pantalla lo explica y puedes volver sin configurar nada.
Las preferencias se aplican cuando ambas herramientas están disponibles en el
turno, con los permisos y confirmaciones habituales.

### Explorar sin credenciales ni llamadas al modelo

```powershell
dotnet run --project src/OmniCore.Cli -- --help
dotnet run --project src/OmniCore.Cli -- sim
dotnet run --project src/OmniCore.Cli -- sim docs/sim/multi-item-plan.yaml --json
dotnet run --project src/OmniCore.Cli -- tui --sim
```

`sim` utiliza escenarios deterministas para mostrar el ciclo de ejecución y los renderizadores, sin atribuirles autenticación ni consumo real.

### Conexión y uso

Configure proveedores y modelos en el directorio **del usuario**, tomando [docs/examples](docs/examples) como referencia. No almacene credenciales en el repositorio. Las reglas de conexión y almacenamiento se documentan en [los ADR](docs/adr/README.md), especialmente en ADR-0011.

En la TUI, **F4 → Cuentas y conexiones → Anthropic…** abre directamente su formulario para guardar la clave, probar la conexión, descubrir modelos y desconectar. El Host conserva la credencial en su almacén protegido; si se guarda sin verificar, el estado se muestra como desconocido. Las fechas anteriores se identifican como históricas cuando la conexión actual no está validada. El acceso a la cuenta ChatGPT también se administra desde el menú de configuración.

En **F4 → Cuentas y conexiones → Cuenta Claude**, **Configurar e iniciar sesión**
permite dar de alta una conexión OAuth desde una instalación vacía. Revisa la
plantilla, guarda y completa la autenticación en el navegador. **Configurar cuenta**
permite cambiar sus opciones sin iniciar sesión; Enter y Tab recorren el formulario.
[Configuración de la cuenta Claude](docs/claude-account-configuration.md).

El formulario permite editar juntos el **User-Agent** y el **mensaje de sistema
del agente**, con foco inicial en el campo editable y navegación por Enter/Tab.
El mensaje complementa las instrucciones del Host; no modifica los permisos.
El diagnóstico de un rechazo HTTP incluye los datos públicos disponibles para
distinguir su causa. La suscripción y el inicio de sesión no garantizan que el
servicio acepte una integración OAuth externa; no se presenta el 429 como resuelto.

**Descubrir modelos** también actualiza los controles de razonamiento que anuncia
Anthropic para esa conexión. En **F3** o `/esfuerzo`, un modelo puede ofrecer
niveles de esfuerzo, pensamiento adaptativo o presupuesto de tokens, según el
catálogo. Las declaraciones manuales de `reasoning` prevalecen. Una cuenta de
Claude por OAuth conserva su ruta de suscripción y usa las capacidades declaradas
para esa ruta; no toma las de una conexión con API key.

Los enlaces web de las respuestas se abren en el navegador predeterminado con un clic.
También puede enfocar la conversación, situar el cursor sobre el enlace con las flechas
y pulsar **Enter**. Arrastrar para seleccionar texto conserva la copia sin abrir enlaces.
En salida plain interactiva se emiten hipervínculos; el gesto de apertura depende de la
terminal (por ejemplo, Ctrl+clic). La salida redirigida conserva el texto original.

```powershell
dotnet run --project src/OmniCore.Cli -- doctor
dotnet run --project src/OmniCore.Cli -- explain "¿Cómo está organizado este repositorio?"
dotnet run --project src/OmniCore.Cli -- ask "Explícame este módulo sin modificar archivos"
dotnet run --project src/OmniCore.Cli -- act "Corrige este test y verifica el resultado"
dotnet run --project src/OmniCore.Cli -- tui
```

`ask`, `act` y la cualificación real pueden llamar al proveedor. Antes de ejecutarlos, verifique la ruta, la facturación y los permisos. `explain` permite inspeccionar el contexto materializado y su fingerprint.

### Atajos de la TUI

| Tecla | Acción |
|---|---|
| `Enter` / `Shift+Enter` | Enviar / salto de línea |
| `/` | Ayuda de comandos |
| `F1` / `Ctrl+F1` | Modo / permisos de ejecución |
| `Ctrl+P` | Paleta global de comandos |
| `F2` / `F3` / `F4` | Panel lateral / elegir modelo / ajustes |
| `F5` | Abrir el chat de la mascota |
| `F6` | Buscar y retomar conversaciones del espacio de trabajo |
| `↑` / `↓` en el selector | Navegación vertical y circular |
| `↑` / `↓` en categorías de Preferencias | Recorrer el menú en ciclo sin entrar a los campos |
| `Enter` / `→` en categorías | Entrar al contenido seleccionado |
| `←` en listas y botones de Preferencias | Volver a las categorías |
| `Ctrl+F` | Buscar en el menú actual |
| `Esc` en un menú | Volver al nivel anterior; desde la raíz, cerrar Preferencias |

En **General y apariencia**, Recargar, Cancelar y Guardar pertenecen al contenido
de esa categoría. En la vista integrada aparecen al entrar a editarla; Cancelar
descarta el borrador de idioma y vuelve a las categorías sin cerrar Preferencias.
Las flechas recorren las opciones dentro del submenú y vuelven a su inicio al
llegar al final. Para regresar a categorías usa izquierda o el control de volver.
En la lista de idiomas, las flechas sólo señalan una fila: clic o Enter elige el
idioma pendiente y **Guardar** lo aplica. Pasar por una fila no cambia el idioma.
Los textos informativos llevan más sangría, tono secundario y separación respecto
de los controles.

**Enter dentro de los menús:** en una lista abre la selección o lleva a su acción
de **Aplicar**; en los campos de un formulario lleva al botón **Guardar** de su
sección. Otro Enter sobre ese botón confirma. En una casilla cambia su estado;
en editores de varias líneas conserva el salto de línea. Los paneles de lectura
permiten pasar a **Volver/Cerrar** con Enter. Los cambios de permisos y las
acciones que requieren confirmación conservan su revisión y cancelación explícitas.

En **Motores locales**, las cinco acciones están juntas en una columna. En el
editor, **Enter** y **Tab** recorren los campos y **Mayús+Tab** vuelve al anterior.
**Espacio** o **←/→** cambian entre Servidor existente y Administrado. Este último
muestra ejecutable, argumentos, directorio y tiempo de espera; **Mayús+Enter**
añade otra línea en argumentos. El último campo lleva a **Guardar**.

En **F3**, selecciona una fila y abre **Nombre corto…** para elegir la etiqueta
que quieres ver en el encabezado y el selector. Un nombre vacío restaura la
presentación original. El motor sigue recibiendo el identificador exacto.

En **F4 → General y apariencia → Tema de colores…** hay **16 temas**:
OmniCore, OpenCode, Claude Light, Claude Dark, Codex, OmniLlama, OmniLlama Light,
Nord, Dracula, Catppuccin Mocha, Catppuccin Latte, Tokyo Night, Gruvbox,
Solarized Dark, Solarized Light y Rosé Pine. Recorrer la lista con flechas o hacer
clic previsualiza los colores inmediatamente en la TUI y en una muestra de texto,
código y herramientas. **Guardar** conserva la elección para próximos inicios;
**Cancelar**, **Esc** o **F4** restauran el tema anterior. La vista previa no escribe
la preferencia ni altera la conversación o el borrador.

Los temas cambian colores de la conversación, panel lateral, menús, campos y foco,
manteniendo la distribución y los controles. Los temas claros también adaptan el
resaltado de código, estados y texto de selección. `NO_COLOR` conserva la interfaz
sin colores. OpenCode toma sus colores base del
[tema público de OpenCode](https://github.com/anomalyco/opencode/blob/dev/packages/tui/src/theme/assets/opencode.json);
Claude y Codex son paletas inspiradas en sus experiencias visuales. Las dos paletas
OmniLlama adaptan los colores de nuestro [omni_llama](https://github.com/juancgomezm-s/omni_llama),
sin incorporar su frontend ni dependencias web.

En **F4 → General y apariencia → Animaciones de carga…** hay 31 efectos y una
elección independiente para espera, razonamiento reportado, respuesta y herramientas.
Al entrar en una fase se abre la lista con búsqueda y vista previa; recorrerla no
guarda cambios. **Elegir** o Enter confirma la animación y Cancelar conserva la anterior.
Los pulsos sobre texto resaltan tres caracteres y sustituyen temporalmente el central:
estrella, símbolos cambiantes o recorrido de ida y vuelta. El texto original se
restaura al avanzar y se conserva como etiqueta accesible de la actividad real.
También hay fuego, lluvia Matrix, plasma, estrellas, figuras y ondas, con variantes
de tres y cinco líneas que reservan espacio bajo el compositor mientras están activas.
Movimiento reducido mantiene el estado sin animación; ASCII ofrece símbolos básicos.
Los efectos, velocidad y preferencias se conservan para próximos inicios.

En el selector puedes elegir con Enter un modelo ya registrado aunque falle la
consulta del catálogo. **Actualizar modelos** permite reintentar sin cerrar el
selector. La búsqueda y la fila señalada se conservan al actualizar; seleccionar
no ejecuta el modelo. [Revisión de navegación y selección](docs/validation/tui-navigation-model-picker-20261016.md).

Si al enviar un mensaje el modelo elegido requiere autorización, **Usar en esta
conversación** concede el permiso y continúa esa misma petición. Enter confirma
una sola acción; se conservan el historial y el mensaje original. El permiso no
se reutiliza para conexiones modificadas ni para repetir una petición ya atendida.
[Validación del cambio de modelo](docs/validation/model-route-resume-20261016.md).

La [prueba real Luna → DeepSeek v4 Flash](tests/OmniCore.Tests/TuiWiringTests.LiveFileHandoff.cs)
comprueba la creación de un archivo, el cambio con `/modelo` y su edición mediante
`filesystem.patch`: una línea modificada y otras 19 intactas, en la misma sesión y
sin reenviar la petición. También verifica una clave que sólo figura en la conversación.
Es una prueba opt-in (`OMNI_LIVE_FILE_HANDOFF=1`); requiere conexiones reales y consume
la suscripción de Luna y créditos de OpenRouter. Sus datos y políticas se aíslan del uso normal.


En **F4 → Modelos y perfiles → Activar modelos…** puedes buscar en la lista
completa, incluidos los modelos del catálogo de OpenRouter, y encender o apagar
cada uno con su interruptor: `[   █]` encendido, `[█   ]` apagado. Clic, Enter o
Espacio guardan el cambio inmediatamente; las flechas sólo recorren la lista.
La preferencia se conserva al reiniciar y apagar el modelo actual no lo sustituye.

Usa **`/modelo`** para elegir con cuál trabajar: muestra únicamente los encendidos.
**F3** abre ese mismo selector. Activar un modelo no lo elige ni inicia una consulta.

El perfil **FullAgent**, concedido explícitamente al modelo, expone todo el catálogo
de herramientas disponible sin reducirlo por rasgos provisionales de cualificación.
Los permisos del proyecto y las restricciones guardadas siguen aplicándose.
`filesystem.write` crea archivos nuevos y conserva el reemplazo de existentes cuando
la política efectiva lo autoriza, con lectura previa y token vigente. Se prefieren
parches localizados: conservan el archivo original, su codificación y el contenido
ajeno al cambio. La conversión automática de escrituras a ediciones está pendiente;
los procesos no pueden ampliar permisos ni evadir presupuestos de mutación.
[Contrato de edición y recuperación](docs/validation/frontier-file-identity-20261017.md).

Los modelos de **OpenRouter** activados también aparecen en **`/modelo` y F3**. Busca `OpenRouter`,
recorre el catálogo y pulsa Enter para elegir uno; la aplicación registra sólo
ese modelo, conserva la conversación y no realiza inferencia al seleccionarlo.
**Actualizar OpenRouter** consulta el catálogo oficial cuando necesites renovarlo;
abrir F3 utiliza la copia guardada. No hace falta registrar cada modelo desde
Preferencias antes de poder encontrarlo en el selector; su interruptor debe estar encendido.
[Validación del catálogo y selector](docs/validation/openrouter-model-picker-20261016.md).

Las opciones disponibles en **F4** se administran desde su menú y no se repiten
como comandos en el autocompletado, el catálogo o la ayuda de la TUI. Los comandos
visibles se reservan para el trabajo de la conversación. Los nombres antiguos
siguen siendo compatibles con la CLI y con automatizaciones existentes.

En **Herramientas y seguridad** se encuentran la inspección de herramientas, sus
preferencias de sustitución y los permisos/confianza. En **Extensiones y habilidades**
están las extensiones, habilidades, automatizaciones, servidores MCP, alias y el
catálogo de comandos. Los alias y las sustituciones se editan por filas; guardar
aplica cambios y volver descarta el borrador. Modelos conserva selección, rutas,
límites de gasto, catálogo y políticas propias de modelos.

### Explicaciones visuales

**F4 → Extensiones y habilidades → Habilidades** incluye **Visual explainer**.
Actívala para la conversación y pide, por ejemplo: «Explícame este flujo con un
diagrama en la terminal» o «Revisa estos cambios y crea un informe HTML local».
Se distribuye con la aplicación; instalar o actualizar OmniCore incluye el paquete.

En la TUI utiliza sus tablas, texto y diagramas verticales sin cambiar la interfaz
ni requerir Python. Los informes HTML se guardan dentro del espacio de trabajo y
se abren en el navegador predeterminado al activar su enlace con clic o Enter.
Activar la habilidad no abre el navegador ni publica contenido. La generación
desde JSON con Python 3 es opcional y no usa dependencias externas.
[Formatos, límites y ejemplo](docs/visual-explainer-evaluation.md).

### Conversaciones y contexto

La conversación muestra encabezados, énfasis, listas y tablas Markdown con
formato. Los ejemplos completos dentro de bloques `md` o `markdown` también se
previsualizan, aunque el modelo no repita el resultado fuera del bloque.
`/fuente` alterna con el original; el historial conserva el texto recibido.
Los bloques de otros lenguajes y los mensajes del usuario siguen siendo literales.

Una conversación admite una ventana de escritura a la vez. Si otra ventana la
tiene abierta, la TUI explica cómo continuar y conserva el mensaje en el editor.
Aceptar el aviso vuelve al chat. Tras cerrar la ventana anterior puedes reenviar
desde la misma conversación; el intento rechazado no llama al proveedor ni
duplica el mensaje en el historial.

| Comando de la TUI en español | Acción |
| --- | --- |
| `/nuevo` | Crear una conversación vacía y conservar la anterior. |
| `/retomar` | Abrir el selector de conversaciones; también funciona con `F6`. Permite buscar y elegir con Enter o con el botón Retomar. |
| `/retomar <id>` | Abrir directamente una conversación del mismo espacio de trabajo. |
| `/limpiar` | Limpiar la vista sin borrar el historial ni cambiar el contexto del modelo. Retomar la conversación recupera la vista completa. |
| `/compactar` | Guardar un resumen extractivo del historial antiguo para el próximo turno, conservando el primer mensaje y las conversaciones recientes. |

Los nombres visibles siguen el idioma de la interfaz. En inglés son `/new`,
`/resume-session`, `/clear` y `/compact`. La CLI también admite `omni nuevo`,
`omni sesiones`, `omni retomar <id>` y `omni compactar`.

Cambiar de modelo conserva la conversación, su plan y las reglas de seguridad.
El encabezado muestra la elección nueva hasta que exista una invocación posterior
que informe el modelo utilizado; releer el historial no recupera como actual un
modelo anterior. La ventana de contexto, las herramientas, las credenciales y
el razonamiento se resuelven y validan para el modelo y proveedor de destino.
Una petición de razonamiento incompatible no se transmite al proveedor.

Los modelos **locales** y las **suscripciones** no quedan bloqueados por topes
monetarios en USD, incluso si una conversación antigua conserva esos valores.
Al abrir o retomar una sesión que sólo autoriza estas rutas, las solicitudes
monetarias antiguas que quedaron pendientes caducan sin detener el Run ni
simular una respuesta del usuario. El historial original se conserva.
El porcentaje de cuota restante es informativo para las preguntas del usuario:
no se pide confirmar cada llamada por estar debajo del 10 %. Los límites reales
del proveedor siguen aplicándose; una cuota baja puede omitir tareas auxiliares
opcionales que consumirían más modelo.

Los controles de gasto para proveedores que cobran por uso o créditos son
opcionales. Los campos vacíos de la configuración actual no activan límites
predeterminados de 5/20 USD. Los límites monetarios guardados en una sesión se
conservan para rutas con facturación monetaria. Cambiar a un proveedor distinto
puede pedir una autorización para esa conversación, con su nombre y forma de
facturación. Las mediciones que el proveedor no informa permanecen desconocidas;
no se convierten en consumo cero.

La compactación automática revisa el contexto **antes de cada solicitud al
modelo** y se activa al alcanzar el **95 % del presupuesto de entrada efectivo**.
Ese presupuesto respeta la ventana declarada y reserva los tokens de salida;
el contador mantiene su precisión exacta o estimada. La cadencia previa por
cantidad de elementos sigue disponible como protección adicional del perfil:
por defecto resume cada 24 elementos antiguos y conserva 12 recientes. Los
elementos incluyen mensajes y resultados de herramientas, no sólo turnos completos.
Si el contenido protegido no cabe, el turno se detiene con un desbordamiento
explícito. Cada checkpoint automático muestra un aviso en la conversación, sin
pedir confirmación. El resumen se guarda por separado: los mensajes y resultados
originales permanecen intactos en el journal y sus artifacts, también al reabrir.
Los mensajes recientes no se truncan ni se sustituyen para hacerlos caber.

La compactación está activa de forma predeterminada. En el `settings.yaml` de
usuario puede desactivarse con `conversation: { autoCompact: false }`; entonces
sólo `/compactar` crea resúmenes y un desbordamiento detiene la solicitud.

El contexto reúne instrucciones, estado vigente del trabajo, contribuciones
habilitadas, historial reciente y checkpoints. Las trazas de razonamiento
visible no se convierten en prosa para los resúmenes. La continuidad nativa
opaca conserva las restricciones de ruta, modelo y proveedor que exija el
adaptador. Los contadores de la interfaz corresponden a las solicitudes
efectivamente enviadas; compactar no inventa una medición nueva.

Los mensajes privados de usuario, las respuestas y los resultados autorizados
de herramientas conservan su texto literal: no se sustituyen ejemplos de claves,
correos u otros patrones por máscaras antes de guardarlos, mostrarlos o enviarlos.
Los artifacts originales pueden consultarse con `artifact.read`, sujeto a los
permisos de la sesión. Los resúmenes pueden abreviar trazas de herramientas como
parte de la compactación anunciada, sin alterar sus originales. Los diagnósticos,
la auditoría y los errores de autenticación conservan su redacción de secretos;
las credenciales siguen almacenándose mediante sus proveedores de secretos.
Los resúmenes periódicos incorporan el checkpoint anterior y las novedades,
priorizando instrucciones, decisiones, cambios, fallos, pruebas y pendientes.
El resumen se envía una vez, sin repetir sus secciones como otro bloque.
Un resumen es una representación limitada: el original permanece disponible;
no se garantiza que todos sus detalles quepan en la siguiente solicitud.

Al final de **Ayuda**, **Acerca de…** muestra el correo de contacto y el GitHub
del proyecto. El enlace se abre sólo al activarlo.

### Pruebas focales

```powershell
# Driver real de Terminal.Gui, journals y proveedores de prueba
pwsh -File tools/test-conversation-rendering.ps1 -Snapshots

# Durabilidad SQLite, sin llamadas a proveedores
pwsh -File tools/test-sqlite-durability.ps1
```

La cualificación quick se ejecuta con `model qualify <modelo> --suite quick`; `--probe-timeout <segundos>` ajusta el límite por probe. Consulte [las condiciones de reproducción](docs/validation/m5-closure-20261007.md) y [el alcance de Qualified](docs/validation/m5-quick-qualification-scope.md) antes de realizar llamadas reales.

## Garantías de diseño

- **El modelo propone; el runtime autoriza.** No ejecuta herramientas ni se concede permisos.
- **El repositorio no controla las credenciales del usuario.** Un workspace no confiable no puede ampliar proveedores, el sandbox ni los permisos.
- **Estado recuperable.** Journal append-only, artifacts verificables y reconciliación tras interrupciones.
- **Contexto con procedencia.** No se confunden datos base64 con texto ni consumo acumulado con ocupación actual.
- **Evidencia honesta.** Ausencia de cuota, precio, resultado o validación se muestra como ausencia.
- **UI desacoplada.** Terminal.Gui y Spectre.Console sólo en CLI; Protocol y Client sin framework visual.

La disponibilidad de aislamiento y las garantías de persistencia dependen del host;
la documentación de arquitectura detalla su alcance. El bloqueo de escritores
cooperantes no equivale a una operación compare-and-swap portable frente a cualquier editor externo.

## Organización del código

<details>
<summary>Ver proyectos y responsabilidades</summary>

| Proyecto | Responsabilidad |
|---|---|
| `OmniCore.Domain` | Identidades, entidades y eventos puros |
| `OmniCore.Abstractions` | Contratos públicos mínimos |
| `OmniCore.Engine` | Lifecycle, planificación, commands y gates |
| `OmniCore.Context` | Contexto, procedencia y compactación |
| `OmniCore.Models` | Adapters, registro, rutas y perfiles efectivos |
| `OmniCore.Qualification` | Probes, evidencia y recomendaciones |
| `OmniCore.Tools` | Catálogo y pipeline de herramientas |
| `OmniCore.Security` | Permisos, secretos y fronteras |
| `OmniCore.Execution` | Procesos y mecanismos de aislamiento |
| `OmniCore.Sandbox` | Aislamiento compartido con OmniCoder |
| `OmniCore.Infrastructure` | SQLite, artifacts y stores |
| `OmniCore.Protocol` | Commands, eventos y DTOs |
| `OmniCore.Host` | Composición y servidor |
| `OmniCore.Client` | Proyecciones y presentación sin framework |
| `OmniCore.Cli` | TUI, plain y JSON |

</details>

## Extensiones locales

Las extensiones usan paquetes locales con manifiesto versionado,
consentimiento ligado a hashes, administración CLI/TUI y vistas declarativas.
Los pilotos Filetree, Agent Flow y Time Machine reutilizan archivos/Git, agentes
y checkpoints de Core; no necesitan Node. El SDK TypeScript permite extensiones
ejecutables en un proceso Node LTS separado, sin depender de Electron.

En la TUI: **F4 → Extensiones y habilidades → Paquetes y vistas**. Instalar no
ejecuta código. Habilitar código confiable requiere consentimiento explícito:
ese proceso tiene acceso del usuario y no constituye un sandbox. La modalidad
restringida se rechaza mientras no exista un backend verificado para este host.

Las vistas abiertas se actualizan en segundo plano. Time Machine permite crear y
abrir una alternativa con conversación y archivos recuperables, conservando el
checkout original. La administración permite actualizar y volver al paquete
anterior sin borrar datos; cada versión resultante requiere habilitación explícita.

Las vistas incluyen formularios nativos de texto, número, opciones y booleanos,
e indicadores de estado, valor y unidad. Guardar valida el formulario completo y
escribe sólo configuración propia declarada, con autoridad humana y snapshot
vigente; el refresh no sobrescribe borradores. Los valores no reportados se
muestran como desconocidos. El SDK incluye un ejemplo ejecutable para probarlos.

![Formulario nativo de extensión, búfer real de Terminal.Gui con paquete de prueba local.](docs/images/settings-extension-form-es-80x25.png)

Captura del driver RGB con el paquete de ejemplo y datos locales: no es una
maqueta ni una prueba de inferencia, y no sustituye la aceptación manual en terminal.

[Instalación, SDK y ejemplos](sdk/extensions/README.md) ·
[Contratos e integración futura de clientes](docs/extensions/client-integration.md) ·
[Plataforma de extensiones](docs/plans/extensions-platform.md).

## Documentación

- [Especificación del producto](docs/spec/OmniCore-v1.md).
- [Decisiones de arquitectura](docs/adr/README.md): los ADR vigentes prevalecen sobre la spec.
- [Arquitectura e invariantes](docs/architecture/arquitectura.md).
- [Contexto, recuperación y terminal](docs/validation/m4-closure-20261005.md).
- [Cualificación de modelos](docs/validation/m5-closure-20261007.md).
- [Continuidad y límites del runtime](docs/validation/m55-closure-plan.md).
- [Contratos de registros y eventos](docs/architecture/pre-m6-record-contracts.md).
- [Propuestas de modo y autoridad](docs/architecture/mode-proposals.md).
- [Menús y preferencias](docs/validation/preferences-main-closure-20261013.md).
- [Respuesta del modelo local y mediciones de rendimiento](docs/validation/local-response-performance-20261022.md).
- [Recuperación de los 42 archivos](docs/validation/recovered-worktrees-20261007.md).

Las capturas de la TUI provienen de fixtures locales; la ilustración de arquitectura
es un diagrama editable, no una captura de validación. [Fuentes y regeneración](docs/images/README.md).

## Licencia

OmniCore se distribuye bajo la [licencia MIT](LICENSE).
Copyright © 2026 Juan Gómez.

Los componentes de terceros conservan sus licencias y avisos originales;
consulta [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md). Su inventario y los
textos upstream pendientes deben completarse antes de distribuir un paquete
que los incluya. La licencia MIT de OmniCore no sustituye esos términos ni
las condiciones de los proveedores o modelos conectados.
