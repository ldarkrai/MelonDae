# Melon~dae 🍉

Melon~dae es una aplicación de escritorio para Windows que prepara imágenes y GIF personalizados para Mudae. Permite encuadrar una tarjeta, editar su animación, exportarla y organizar las imágenes de cada personaje en Image Chest. Está escrita en Rust con egui y diseñada para equipos con gráficos integrados y memoria limitada.

## Descargar para Windows x64

[Descargar el instalador](https://github.com/ldarkrai/MelonDae/releases/download/v0.2.1/Melondae-0.2.1-windows-x64-setup.exe) · [Descargar el ZIP portable](https://github.com/ldarkrai/MelonDae/releases/download/v0.2.1/Melondae-0.2.1-windows-x64-portable.zip) · [Ver publicaciones y sumas SHA-256](https://github.com/ldarkrai/MelonDae/releases)

Ejecuta el instalador para instalar la aplicación en tu cuenta de Windows. Si prefieres el ZIP portable, extráelo completo y abre `melondae.exe`.

## Qué puedes hacer

- **Crear tarjetas.** Abre imágenes y videos, arrastra archivos, pega desde el portapapeles o importa un enlace directo. Ajusta el recorte, el borde y el color. Exporta a PNG, JPEG, WebP o GIF.
- **Editar animaciones.** Recorta un tramo, cambia los FPS o la velocidad, reordena fotogramas y anima el encuadre con fotogramas clave. Puedes invertir la animación, aplicar boomerang, extraer un fotograma o exportar un GIF con un tamaño objetivo.
- **Organizar trabajos.** Guarda proyectos, reutiliza presets, procesa una cola de exportación y clasifica las tarjetas en una biblioteca local por personaje, serie y etiquetas.
- **Gestionar galerías de Image Chest.** Navega por tus publicaciones en cuadrícula o lista, busca y selecciona imágenes, crea publicaciones, añade y elimina fotos y cambia el título, la visibilidad o la marca NSFW. Las cargas se envían en tandas de hasta 20 imágenes por publicación. Puedes gestionar etiquetas locales desde la aplicación y editar las etiquetas remotas en Image Chest.
- **Preparar comandos para Mudae.** Genera comandos `$ai` a partir de las imágenes seleccionadas y ajusta el máximo de enlaces por comando. La aplicación divide el resultado para respetar el límite de 2.000 caracteres y puedes pegar cada comando en Discord.

La edición de archivos locales funciona sin conexión. La integración con Image Chest requiere un token y está en beta. Melon~dae es un proyecto independiente de Mudae, Discord e Image Chest.

## Requisitos y compilación

La plataforma objetivo es **Windows 10 u 11 x64**. Para compilar, instala Rust con Rustup, MSVC y el Windows SDK. Desde una consola de desarrollo x64 de Visual Studio, ejecuta:

```powershell
$env:CARGO_BUILD_JOBS = '1'  # Útil en equipos con 4 GB de RAM.
cargo run -p melondae-app --locked
```

Para abrir videos, coloca `ffmpeg.exe`, `ffprobe.exe` y sus DLL, si corresponde, en `bin/` al lado del ejecutable. También puedes definir `MELONDAE_FFMPEG_BIN` con la ruta absoluta a la carpeta que los contiene.

[Guía en español](docs/MANUAL.es.md) · [English user guide](docs/MANUAL.en.md) · [Avisos de terceros](docs/THIRD_PARTY.md)

## Posibles mejoras

- Añadir una caché de miniaturas en disco con tamaño configurable para acelerar la reapertura de galerías grandes.
- Incorporar comparaciones lado a lado y detección de duplicados para facilitar la clasificación de imágenes.
- Ayudar a recuperar cargas interrumpidas mostrando qué imágenes ya se confirmaron y cuáles faltan por subir.
- Explorar el seguimiento automático de un sujeto dentro del recorte y medir su costo en equipos con gráficos integrados.
