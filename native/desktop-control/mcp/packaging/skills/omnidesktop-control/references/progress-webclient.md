# Progress OpenEdge WebClient y Corbiz

## Seleccionar y recuperar el foco

Filtra `desktop_list_windows` con `app:"prowc.exe",title_contains:"(QA)"`. Comprueba título, entorno e identidad. Descarta auxiliares `ProOwnerWin` sin área visible. Si la tarea sólo requiere leer, prueba antes `desktop_get_window_state` sobre el id y PID elegidos. Que la barra principal sea pequeña puede ser normal.

Si necesitas el primer plano y está autorizado, llama una vez a `desktop_activate_window` con `fallback:"task_switcher"` si se anuncia. Cuando sólo interesa el foco, usa `include_effects:false`. El servidor prueba primero la vía directa. No envíes Ctrl+Alt+Tab ni Enter a mano. Reserva `activation:"task_switcher_only"` para pruebas solicitadas del selector.

Verifica `activated`, `window.id`, `window.foreground` y que la ventana esté restaurada. Obtén referencias nuevas. Si falla el selector, revisa `context.task_switcher.context` y comprueba si hay un aviso modal. Que se haya enviado la selección no garantiza el foco. Si sigue bloqueado, pide al usuario que enfoque el destino y usa `desktop_wait` con `until:{foreground:{id}}` antes de continuar.

## Inventariar sin ejecutar

Usa `desktop_get_window_state` con la ventana observada y estos argumentos adicionales para leer Mantenimientos en bloque.

```json
{"menu":{"path":["Mantenimientos"],"max_depth":4,"max_items":1000},"response_format":"text"}
```

- Si buscas exclusivamente «Impresoras Cajero», limita `menu.path` a `["Mantenimientos","Ventas","Configuración"]`. Si también se solicitan otras ramas de Mantenimientos, usa la consulta en bloque anterior como primera lectura. Reutiliza sus resultados antes de solicitar submenús. Compara la etiqueta exacta con las hojas devueltas. Distingue «Impresoras Cajero» de «Impresoras Cajero Manual». La ruta de lectura termina en el padre.
- La fuente `win32` puede incluir opciones fuera de pantalla. Conserva el orden, los duplicados y los estados deshabilitados. Para distinguir dos ramas Reto90 usa `{"name":"Reto90","occurrence":2}` en el segmento correspondiente de `menu.path`.
- Continúa sólo las ramas con `children_pending` o lectura parcial. Si se agotó `max_items`, consulta cada padre pendiente por separado. Da por completo únicamente lo respaldado por `complete:true` sin truncamiento ni hijos pendientes. Con `accessibility_visible` sólo conoces la parte visible.
- Si se permite desplegar y la lectura está incompleta, `desktop_select_menu` con `dry_run:true` comprueba una ruta de etiquetas únicas sin invocar la hoja. Puede activar la ventana y abrir submenús. Omítelo si se pidió no abrirlos. Limita `max_items`. Ante duplicados, vuelve al padre. No uses Enter ni clic en una hoja para descubrir qué hace.

## Abrir una función autorizada

Pasa a `desktop_select_menu` la ruta completa de cadenas exactas, incluida la hoja. El servidor maneja menús desplazables. Conserva los efectos si esperas un formulario o aviso. Si la lista es dinámica, observa el menú visible tras el desplazamiento y detente si no hay avance.

En «Capturas → Ventas → Pedido», un `ProAlertBox` puede bloquear la ventana principal. Lee `dialog.text` y sus botones. Informa de avisos de timbrado antes de decidir. Una orden de abrir el formulario no autoriza confirmar un pedido. Si aparece el error 293 de un archivo `.r`, conserva el nombre y la ruta informados para revisar despliegue y PROPATH. Tras resolver un aviso, confirma qué formulario se abrió por título y controles.
