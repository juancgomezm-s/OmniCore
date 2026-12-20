# OmniDesktop Control 0.7.25

Se mantiene la optimización de 0.7.24 con reutilización de observaciones en
`execute_form`. Se añade resolución selectiva en vivo para cada escritura
que reutiliza una referencia. Un homónimo creado durante el formulario impide
la escritura ambigua. Una selección que pudo expandir o desplazar un control
no se repite automáticamente por pérdida de foco.

Por decisión del usuario, el movimiento y los clics del ratón conservan el
comportamiento de 0.7.24, incluida la recuperación acotada de foco. Esc cancela.
Las acciones individuales emplean el mismo observador y el botón Cancelar del
banner sigue siendo accesible cuando la entrada del ratón se retiene.

## Validación Windows local

Se validó el motor Rust (37 aprobadas, una prueba de hooks interactiva omitida
por defecto) y `python scripts/validate-local.py --scope quick` (correcto).
En un formulario ficticio de 34 controles, 0.7.24 requirió 3449,9 ms (una muestra)
y 0.7.25 una mediana de 9211,4 ms (tres muestras: 9982,1, 9211,4 y 8558,3 ms).
La validación en vivo añade coste, pero la petición sigue siendo un único
`execute_form`. El ratón pudo moverse y hacer clic, se recuperó el foco de una
ventana distinta, el teclado canceló la solicitud y el campo homónimo no fue
escrito. El banner permaneció delante sin tomar foco; recuperó su orden superior
en 26,2 ms y el marco midió 13 px al 125 %.

La prueba se realizó en Windows 11 x64 build 26300. Queda pendiente Corbiz QA
sobre Windows Server 2019. No se solicitó CI remota.
