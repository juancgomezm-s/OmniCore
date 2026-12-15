# Instalación local del mantenimiento de Claude — 2026-11-27

## Resultado

Por solicitud de Juan se actualizó la instalación que resuelve su comando
habitual `omni`, desde **0.1.1-rc.26** a
**0.1.1-rc.29+local.1ceeb772**. Se abrió esa instalación en Windows Terminal;
se comprobó que el proceso ejecuta su DLL instalada, no el binario del worktree.

El formulario permite editar **User-Agent** y **Mensaje de sistema del agente**
juntos, visibles desde el inicio, y guardar ambos. La reparación funcional y
las 56 pruebas de teclado/validación se registran en
[el acta del mantenimiento](claude-configuration-navigation-20261127.md).

El destino es el paquete `node_modules/omnicore-cli` del prefijo Node.js que ya
contenía los shims `omni.cmd` y `omni.ps1`. No se cambió PATH, Node.js, .NET,
el perfil de terminal ni los valores de los campos del usuario.

## Construcción del paquete local

- Fuente exacta: `1ceeb77221ee7bffa665a8f69c1166a39f4fa458`, exportada mediante
  `git archive` a un directorio temporal aislado. El checkout de trabajo quedó
  sin cambios de código y no se modificó el checkout ajeno de Main/M9.
- Compilación Windows x64, SDK .NET 10.0.403, framework net10.0, Release,
  framework-dependent, con versión informativa marcada explícitamente como local.
- Se reutilizó el componente de escritorio del paquete rc.29 previamente
  verificado. El archivo original conserva SHA-256
  `cc7ad0551dd657be51deb36e82757978c58b4a30b5a26710d9a36ce0e4a6f5a9` y la
  evidencia de firma/publicador de su entrega. El código Rust no cambió entre
  el commit de esa publicación y la fuente local.
- El pin generado del componente nativo se ajustó únicamente en la copia
  temporal de fuentes al ejecutable reutilizado, SHA-256
  `caa35aeb93d11c55904b35b1fab08660999a6e18779a5babcf8ade6dfb68d4d8`.
  La verificación productiva `verifyPublishedDesktop` aprobó el paquete. No se
  deshabilitó el control de hash ni se alteró el pin del checkout original.
- Se conservaron el verificador de publicaciones y demás componentes del
  paquete base; los ensamblados y lanzadores se generaron/copiaron desde la
  revisión local. No se atribuye una firma de GitHub al paquete local modificado.

Comando central de compilación: `dotnet publish <fuente>/src/OmniCore.Cli/OmniCore.Cli.csproj
--configuration Release --framework net10.0 --runtime win-x64 --no-self-contained
--output <paquete>/dist/npm --property:UseAppHost=false`, junto con las propiedades
de versión y commit locales. Empaquetado mediante `npm pack --ignore-scripts`.

Archivo local: `omnicore-cli-0.1.1-rc.29+local.1ceeb772.tgz`, **58 031 976 bytes**,
SHA-256 `f7c2a85c0102bc5242e1be949c3970c275fc5257c6fb5e8d671cbd5e7767326b`.
La CLI instalada tiene SHA-256
`74629caf3793b6b057556edb9b54525a739b7a2945c154aa9ab4277a1816eb17`.

## Validación e instalación

- `python scripts/validate-local.py --scope quick`: aprobado;
  `%TEMP%/omnicore-local-validation-mzkfckaj/summary.json`.
- Primera instalación en un prefijo temporal mediante `npm install --global
  --ignore-scripts --no-audit --no-fund --prefix <prefijo-prueba> <archivo-local>`.
- `python <fuente>/scripts/smoke-npm-install.py <prefijo-prueba> <evidencia>/smoke`:
  aprobado. Comando de ayuda, simulación determinista, journal real persistido,
  verificación del journal y WebP de fixture; sin proveedores ni cuentas reales.
- Instalación personal mediante el mismo comando npm, con el prefijo real.
  Nueve componentes críticos, incluidos CLI, Host, Client, Models, binario de
  escritorio y lanzadores, coinciden con la instalación del paquete probado.
- Aceptación de arranque del comando instalado: `omni.cmd --help`, con datos y
  configuración aislados. No se usaron los journals o cuentas del usuario como
  fixtures.
- Los **13 archivos** de configuración y perfil existentes comparados mediante
  hash conservaron su contenido al terminar la instalación, antes de abrirla.
  El paquete anterior se conservó temporalmente como recuperación de aplicación;
  no se copiaron credenciales ni sesiones a ese paquete.

La primera verificación de instalación detectó la normalización que npm hace
del fin de línea del shebang en `bin/omni.js`; restauró automáticamente rc.26.
Se confirmó que sólo cambiaba ese fin de línea, se corrigió la comparación para
usar como referencia la instalación ya probada del mismo archivo, y la segunda
instalación terminó correctamente. No se aceptó una instalación parcialmente
verificada ni se relajó la comparación de los ensamblados.

La ventana usa el perfil **OmniCore** existente, Consolas 12 pt (16 px a 96 DPI)
y ClearType. La aplicación conserva mascota y preferencias de panel compacto.
La aceptación del teclado físico y los valores finales del usuario siguen
siendo manuales.

## Alcance y evidencia

Es una compilación local de prueba, no una release publicada. La lógica existente
identifica las versiones informativas con `+` como desarrollo y no activa su
actualización automática de arranque; no se cambiaron las preferencias del
updater. No se certifica aquí un recorrido de actualización manual.

La reparación de edición/guardado no resuelve ni acredita la inferencia OAuth
nativa: no se enviaron peticiones a Anthropic durante esta instalación. No se
reconstruyó Rust ni se ejecutó suite completa, CI remota, push o publicación.
No se utilizó GPU, Ubuntu ni se modificaron otros productos o el trabajo de M9.

Evidencia en `%TEMP%/omni-local-ui-install-20261127/`: `prepared.json`,
`installed.json`, `publish.log`, `quick.log`, `smoke.log`, hashes de preferencias,
logs de instalación y scripts exactos de preparación/instalación.
