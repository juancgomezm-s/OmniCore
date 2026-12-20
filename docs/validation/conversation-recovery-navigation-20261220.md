# Navegación tras recuperar un turno incompleto — 2026-12-20

## Fallo y corrección

Juan informó que el selector «Nueva conversación / Retomar existente» mostraba
«Interrumpe o termina el turno activo antes de cambiar de conversación» aunque
no hubiese una inferencia ejecutándose. El Host rechazaba el cambio si encontraba
cualquier `TurnStarted` sin `TurnCompleted`/`TurnAbandoned`, confundiendo un
registro durable recuperado con trabajo vivo. La TUI ya tenía un bloqueo propio
para sus tareas en ejecución; el aviso de la captura procedía del guard del Host.

Se incorporó un registro de actividad con ámbito desechable, compartiendo el
gate de admisión/selección. Cubre los turnos del runtime, workflows y callbacks
Explorer, y se libera también cuando fallan. La navegación consulta además los
agentes activos/en espera. Una conversación con un turno incompleto puede dejarse
y retomarse si no tiene ejecución viva; su historial no se cierra ni se abandona
para poder cambiar el selector. Cuando otra instancia conserva el writer lease
de ese turno, se respeta su propiedad. Compactar o renombrar siguen conservando
sus restricciones para turnos sin terminar.

La corrección no cambia permisos, modos ni el contrato durable y no reintenta
efectos inciertos. No añade controles ni recursos de interfaz: utiliza los
diagnósticos ya localizados.

## Validación local

Windows x64. `dotnet build OmniCore.slnx --no-restore --verbosity quiet` aprobado,
cero errores y advertencias tras la corrección. La primera compilación encontró
una referencia ambigua a `Task` en una prueba nueva; se calificó como
`System.Threading.Tasks.Task` antes de ejecutar las pruebas.

- Foco inicial: **59/59**, sin omisiones. Apertura TUI, navegación, propiedad,
  historial y ciclo de vida de conversaciones.
- Integración con Main `b7d5ba66`: compilación aprobada y **86/86**, sin omisiones.
  Incluye el foco anterior, importación entre procesos, confinamiento de fuentes,
  enrutamiento/seguridad de Session y separación de admisión/ejecución.
- El foco nuevo cubre turnos recuperados con y sin paso de modelo pendiente,
  creación y vuelta a la conversación original sin modificar su secuencia,
  rechazo durante ejecución real, liberación tras éxito/fallo, lease de otra
  instancia y desbloqueo cuando esa instancia termina.
- `python scripts/validate-local.py --scope quick`: aprobado. Evidencia en
  `%TEMP%/omnicore-local-validation-ayouqj29/summary.json`.
- `git diff --check`: aprobado.

Comando focal integrado: `dotnet test --project
tests/OmniCore.Tests/OmniCore.Tests.csproj --no-build --no-restore --filter
'FullyQualifiedName~SessionOpening|FullyQualifiedName~ConversationLifecycleTests|FullyQualifiedName~SessionOwnership|FullyQualifiedName~ConversationHistoryCanonicalTests|FullyQualifiedName~Native_transcript_import|FullyQualifiedName~WorkspaceConversationImportSourceTests|FullyQualifiedName~SessionRoutingHostIntegrationTests|FullyQualifiedName~SessionSecurityCompletionGateTests|FullyQualifiedName~Conversation_admission_is_separate'
--parallel none --output Normal --no-progress`.

Todas las pruebas usan datos/configuración de fixture aislados. No hubo cuentas
reales como fixtures, inferencia, GPU, suite completa, reconstrucción Rust ni CI
remota. La cobertura es Windows, no acredita otras plataformas.

## Instalación local y respeto del trabajo ajeno

La instalación tenía una versión local de otra sesión:
`0.1.1-rc.30.local.7bd217b`, con OmniDesktop 0.7.27. Se conservó esa base y se
aplicaron únicamente los tres archivos Host de la corrección
`f2a2360870616f53a3aaa5129a22547e1e5c44da`, verificando que esos archivos base eran
idénticos a los del corte previo probado. No se sustituyó el escritorio por otro
paquete ni se incorporó automáticamente el MCP nuevo de Main a esta instalación.
La rama de código integra los avances de Main sin cambiar el checkout ajeno.

Versión local instalada:
`0.1.1-rc.30.local.7bd217b+conversationfix.f2a23608`.
Base de fuentes: `7bd217b7545b40225ca70b82dda1dedbec05e562`.
Se construyó Release/net10.0/win-x64 en una copia temporal y se reutilizó el
componente nativo cuyo hash coincide con el pin de esa base:
`7a8282f66a5b8841c73b4217b68ea976facdaed80cc67faf696273272c967551`.
La verificación productiva de ese pin aprobó, sin alterarlo ni desactivarlo.

Paquete local: 250 300 398 bytes, SHA-256
`5eb4ff76ee184905873fad08bc49ed3a47edee6085287dbe9957cc6bbd1f951b`.
Se instaló primero en prefijo temporal; el smoke de ayuda, simulación, journal
y WebP aprobó. Antes de la instalación personal se comprobó que su versión y
componentes base no hubieran cambiado por otra sesión. Se guardó un paquete de
recuperación de la aplicación, sin sesiones ni credenciales.

Tras instalar, **121 componentes** coinciden con el prefijo temporal probado;
**19 archivos** de configuración/perfil conservaron sus hashes. Mascota, panel,
fuente/ClearType, escritorio y preferencias siguen conservados. SHA-256 de
`omni.dll`: `8228d32a04adbdd8b3b69ea3e19eaaa8d27351586ef7738af1d9f09e9aa8ac20`.

Un probe de los ensamblados instalados creó un journal SQLite descartable y un
Run/Lane/Turn válido con paso de modelo sin cierre. La instalación anterior
reprodujo el rechazo; la nueva devolvió `newConversation=ok` y
`resumeConversation=ok`, conservando la secuencia original y sin añadir cierre
o abandono. No invocó modelos ni utilizó el historial personal. El probe cargó
SQLite nativo según la distribución del paquete; sus errores iniciales de
resolución de DLL eran del montaje del probe y no se contaron como reproducción.

El arreglo está instalado localmente y guardado en la rama de trabajo. No se
publicó una nueva release ni está incluido todavía en el paquete de
`omni update`. La versión local con `+` conserva el tratamiento de desarrollo
del updater de arranque.

Publicación posterior autorizada el mismo día: la integración en Main y la rc.32
disponible mediante `omni update` se registran en
[el acta de publicación](publication-rc32-20261220.md).

## Evidencia

`%TEMP%/omni-conversation-recovery-20261220/`: builds, `tests.log`,
`integrated-tests.log` y `local-hotfix/`, con fuentes base/parche, scripts,
paquetes, `prepared.json`, `installed.json`, smoke y comparación de preferencias.
`acceptance-before-final.log` reproduce el rechazo anterior y
`acceptance-after.json` registra el resultado corregido con el Host instalado.
