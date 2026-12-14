# Melon~dae · Guía del editor

Melon~dae prepara imágenes y animaciones personalizadas para Mudae. Es una aplicación independiente.

## Abrir y encuadrar

- Abre con **Ctrl+O**, arrastra un archivo al área de trabajo o usa **Ctrl+V** para pegar una imagen o archivos. Puedes abrir PNG, JPEG, WebP, BMP, TIFF, GIF y APNG. TIFF abre la primera página.
- Para video, coloca FFmpeg y FFprobe en `bin/` junto al ejecutable o define `MELONDAE_FFMPEG_BIN` con la ruta absoluta a ese directorio. Se admiten MP4, WebM, MOV, MKV y AVI según los códecs disponibles en ese build.
- Elige Vertical (225×350), Horizontal (350×225), Cuadrado (350×350) o Personalizado. Arrastra el marco o sus esquinas. La rueda amplía el recorte en el punto del cursor. **Pan**, **Ajustar** y **100 %** controlan la vista.
- El borde blanco interior se activa por defecto. Puedes cambiar grosor y color con HEX, cuentagotas o muestras de color. Usa **Resultado** para evaluar la carta con ajustes y borde.

## Animación y exportación

- En animaciones, usa la línea temporal para navegar, reproducir y establecer inicio y fin. En **Keyframes de recorte**, activa el recorte animado, añade claves y ajusta el marco.
- Para borrar o mover fotogramas, abre **Orden y selección de fotogramas**. En videos, indexa primero el tramo. La lista editada conserva ese tramo y su muestreo hasta que la descartes explícitamente.
- Usa **Ctrl+E** para guardar. PNG conserva alfa y color exacto del borde. JPEG admite calidad y fondo sólidos. El encoder WebP produce archivos sin pérdida. Para extraer un fotograma, cambia de GIF a **Extraer fotograma**.
- Las opciones GIF permiten conservar tiempos o cambiar FPS, aplicar perfiles, modificar orden y velocidad, y elegir tratamiento de transparencia. El objetivo de tamaño usa MB decimales. Si no se alcanza, puedes conservar el mejor intento comprobado o cambiar los ajustes y exportar de nuevo.
- Si el nombre ya existe, elige otro. El editor protege el archivo de origen y el archivo que ya ocupa el destino.

## Proyectos, cola y biblioteca

- Guarda el proyecto con **Ctrl+S** y crea otra copia con **Ctrl+Shift+S**. El proyecto `.melondae` registra la edición y conserva una referencia al medio. Si moviste el original, puedes indicar su ubicación al reabrir. Al iniciar, el editor ofrece recuperar una copia automática si la encuentra.
- Para exportar varios archivos, abre **Cola**, elige la carpeta de destino y añade la edición actual o archivos con ajustes compartidos. Marca trabajos pendientes y usa **Vista previa** para ver cómo quedará su primer fotograma antes de aplicar un preset. Los trabajos se procesan uno por uno. Una interrupción requiere reintentar el trabajo. Usa el sufijo automático para evitar colisiones.
- **Presets** guarda las dimensiones, un perfil GIF o la edición y las opciones de exportación. Para modificar uno, cambia los controles del editor y elige **Guardar ajustes actuales**. Importar y exportar usa archivos JSON individuales.
- **Biblioteca** registra exportaciones existentes. Puedes asignar personaje, serie y etiquetas, buscar y corregir un archivo movido. El registro puede crear una copia bajo la carpeta de datos. Exporta la consulta actual en JSON o crea un respaldo de toda la base SQLite desde Biblioteca.
- Usa **Importar URL…** para un enlace público directo a un medio. En el navegador, abre la página de origen y elige **Copiar dirección de la imagen** sobre la imagen. El límite es de 100 MiB. El editor conserva una copia local para que puedas reabrir el proyecto sin conexión.

## Compartir con Mudae

- Abre **Mudae**, escribe el nombre del personaje, pega un enlace HTTPS directo y copia `$ai`. El comando se ejecuta manualmente y requiere permisos de moderador.
- Para Image Chest, exporta la tarjeta y pulsa **Compartir…**. Introduce tu token y elige si deseas guardarlo en el Administrador de credenciales de Windows. **Probar conexión** valida el token sin subir archivos. Selecciona la visibilidad antes de pulsar **Subir a Image Chest**.
- Si solo aparece el enlace de la publicación, cópialo como tal o pega un enlace directo para construir el comando. Un rechazo de autenticación señala el token o sus permisos. Si aparece un código HTTP, el servidor respondió y puedes consultar el estado del servicio. La integración está en beta hasta comprobar un GIF real en Image Chest y Mudae.

### Gestionar publicaciones por personaje

- Abre **Mis galerías** en la barra del editor y pulsa **Cargar mis publicaciones**. Busca una galería por título o etiqueta local y carga más páginas si lo necesitas.
- En **Imágenes**, elige **Miniaturas** o **Lista**. Puedes ajustar el tamaño de las miniaturas, buscar por nombre o formato y ordenar por nombre, formato u orden de publicación. Ctrl + clic alterna una imagen y Mayús + clic selecciona un rango en la vista actual. Doble clic abre la vista previa de una imagen. Con una sola imagen seleccionada, la barra ofrece **Ver**, **Editar imagen**, **Copiar enlace** y **Borrar de Image Chest…**.
- En **Publicación**, edita el título, la visibilidad, el estado NSFW o las etiquetas locales. Pulsa **Guardar en Image Chest** para enviar los cambios remotos. **Borrar de Image Chest…** pide confirmar la eliminación del archivo remoto. Comprueba si ya usaste el enlace en Mudae antes de borrarlo.
- Para crear una galería, elige **Nueva galería**, completa el título, selecciona los archivos y pulsa **Crear publicación y subir imágenes**. Una selección de 40 archivos crea la publicación con 20 y añade los otros 20 al mismo post. Si se confirma solo una parte, revisa la cantidad confirmada. Ante una respuesta incierta, revisa la galería en Image Chest y vuelve a seleccionar solo los archivos que faltan.
- El nombre para `$ai` y las etiquetas locales pueden guardarse por galería. Para editar las etiquetas de Image Chest, abre la publicación desde su enlace. La API pública documenta el título, la visibilidad y el estado NSFW como campos editables.
- En **Mudae**, confirma el nombre exacto del personaje y pulsa **Generar comandos $ai**. Si hay una selección, se usan sus enlaces compatibles. Si la selección está vacía, se usa toda la galería. Cada comando llega hasta 2.000 caracteres y el máximo de enlaces se puede ajustar. Copia y pega cada comando por separado. El servidor de Mudae aplica sus propios permisos y límites por personaje.

## Instalación y solución de problemas

- Para usar el ZIP portable, extráelo completo a una carpeta donde puedas escribir. Mantén `portable.flag` y `bin` junto a `melondae.exe`. El instalador por usuario permite crear un acceso directo en Inicio. Al desinstalar se conservan los datos del editor y las exportaciones.
- Si el editor muestra que falta FFmpeg, comprueba que ambos auxiliares y sus DLL estén dentro de `bin`. Si falla un archivo concreto, revisa el códec del video o vuelve a exportarlo desde su aplicación de origen en MP4 con H.264.
- Si el destino está protegido, ocupado o sin espacio, exporta en una carpeta donde puedas escribir y comprueba el almacenamiento disponible. El archivo original y las exportaciones existentes se conservan. Los registros de diagnóstico se guardan junto a los datos del editor.

## Datos y compilación

El programa guarda idioma, tema y otras preferencias en `%LOCALAPPDATA%\Melondae\settings.json`. Si existe `portable.flag` junto al ejecutable, usa `data/settings.json` en ese directorio.

Para compilar en Windows x64, usa Rustup y una consola de desarrollo con MSVC y Windows SDK. Ejecuta `cargo run -p melondae-app --locked`. En equipos con 4 GB, usa `CARGO_BUILD_JOBS=1`.
