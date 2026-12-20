# Formularios, listas y controles visuales

## Cambiar un campo y continuar

Busca por nombre y tipo. Si hay etiquetas repetidas, añade `find.within` con el nombre y tipo del panel. Para verificar un valor no sensible usa `find.include_value:true`. Si se admite `desktop_set_value`, úsalo directamente. Para escribir por teclado, enfoca el área editable y verifica a qué control llegaron el foco y el texto. No pegues teclas de control dentro del texto.

Si al llenar Cliente se habilita Saldo en la misma ventana, añade a la acción los siguientes campos cuando el esquema lo permita.

```json
{"wait_until":{"name":"Saldo","control_type":"Edit","enabled":true},"wait_timeout_ms":3000,"include_effects":false}
```

La condición prueba que el campo está habilitado, no que el importe sea correcto. Si debes leer el saldo, pide su valor. Si se espera un diálogo, conserva los efectos. Para servidores sin `wait_until`, usa `desktop_wait` con `until.element` que incluya la ventana, nombre, tipo y `enabled:true`. Para un diálogo nuevo usa `until.window_appears` con filtros de PID y propietario.

## Listas y desplazamiento

1. Localiza el `ComboBox` o `List` y usa `desktop_click_element` con su referencia y `option` exacta. Verifica la selección o el cambio dependiente.
2. Ante `OPTION_NOT_EXPOSED`, comprueba si el desplegable tiene otra ventana del mismo proceso. Observa su región visible. Si la lista crea filas al desplazarse, usa `desktop_scroll` dentro del control, con `scrollY` positivo para bajar. Compara la primera y última etiqueta visibles tras cada desplazamiento. Detente al llegar al final, si se repite la misma vista o si no puedes distinguir las coincidencias.
3. Para un panel recortado busca `ScrollBar` y `Thumb` con `include_bounds:true`. Si procede, arrastra el pulgar dentro de su pista. Si la ventana entera es pequeña, `desktop_set_window_layout` admite `maximize`, `restore` y `resize` con `width` y `height` físicos. Verifica el tamaño real y vuelve a ubicar los controles.

## Visión y arrastre

Para iconos, gráficos y diseñadores pide el recorte necesario desde el inicio. `screenshot_region` usa `x,y,width,height` físicos relativos a la ventana. Con `screenshotId`, los puntos se expresan en píxeles de esa imagen, incluso si hubo escala o recorte. Sin él, son relativos a la ventana. No sumes el origen dos veces. Usa `image_scale:1` para letras pequeñas. `find.within` filtra controles y no restringe píxeles.

Con `visual:"changes"`, pide una región de hasta 307200 píxeles para un cambio breve sin señal accesible. Sólo la última imagen admite acciones. Una anterior marcada `historical` sirve para comparar. Tres muestras pueden perder una transición. En pantallas estables basta una observación.

Para mover un control en un diseñador, confirma el modo de diseño, el tirador y un destino aceptable. Usa `desktop_drag` con `from_x,from_y,to_x,to_y` de la misma referencia. `duration` se mide en segundos y `destination_hold_ms` en milisegundos. Comprueba el resultado antes de volver a arrastrar.

## OCR sin adjuntar imágenes

En `desktop_get_window_state`, usa `ocr.query` con `include_text:false,include_screenshot:false`. Sin región, el servidor puede resolver la etiqueta por accesibilidad. Para texto pintado, acota `ocr.region` y usa `region_space:"window"` si las coordenadas son de ventana. No combines `ocr` con `find`, `menu` ni `screenshot_region`. El idioma predeterminado es `es+en`.

En el Explorador, busca el nombre completo. Si necesitas OCR, excluye iconos con `ignore_left_px` dentro de la región. Revisa `confidence`, `match_score`, palabras omitidas y extensiones. Una coincidencia visual no acredita que el control esté habilitado. Si es ambigua o parcial, precisa el objetivo antes de actuar.
