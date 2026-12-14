# Terceros

- eframe y egui 0.33.3, MIT o Apache-2.0. El renderer seleccionado es Glow.
- image 0.25.10, MIT o Apache-2.0. Decode por firma y encoders estáticos.
- fast_image_resize 6.2.0, MIT o Apache-2.0. Procesamiento de fotos en un solo hilo sin Rayon.
- arboard 3.7.0 (MIT o Apache-2.0) y rfd 0.17.2 (MIT), para portapapeles y diálogos de Windows.
- gif 0.14.2, MIT o Apache-2.0. Codifica GIF de paleta fija y sondea sus metadatos. `image` compone GIF, APNG y WebP.
- fs4 0.13.1, MIT o Apache-2.0, para consultar espacio disponible en el volumen del spool. [Documentación y licencias de fs4](https://docs.rs/crate/fs4/0.13.1).
- rusqlite 0.37.0, MIT, enlaza SQLite de dominio público mediante el código fuente incluido. [Metadatos de rusqlite](https://docs.rs/crate/rusqlite/0.37.0) y [licencia de SQLite](https://sqlite.org/copyright.html).
- Reqwest 0.12.28, MIT o Apache-2.0, usa Rustls y raíces de WebPKI. [Metadatos de Reqwest](https://docs.rs/crate/reqwest/0.12.28).
- MSVC 14.51 y Windows SDK Microsoft.Windows.SDK.CPP.x64 10.0.26100.3916, herramientas de desarrollo ajenas a la distribución.
- FFmpeg y FFprobe 8.1.2 essentials, Gyan Doshi, solo para pruebas locales. Archivo `ffmpeg-8.1.2-essentials_build.zip`, SHA-256 `db580001caa24ac104c8cb856cd113a87b0a443f7bdf47d8c12b1d740584a2ec`. El build declara `--enable-gpl --enable-version3`. Ejecutables y archivo quedan fuera de Git.
- FFmpeg y FFprobe para distribución. `scripts/build-ffmpeg.sh` usa FFmpeg 8.1.4 desde el archivo fuente verificado `8155bdaf6640bfcec206d543a152832d1737a225eb64edf7d9e4f912f0f04bac`, con DLL LGPL 2.1 o posterior y detección automática de bibliotecas apagada. El empaquetador incluye el código fuente correspondiente y la configuración de compilación. [Descarga y firma de FFmpeg](https://ffmpeg.org/download.html#releases).
- AccessKit mediante eframe, MIT o Apache-2.0. El paquete recopila avisos de las dependencias Rust activas en x64. [AccessKit](https://github.com/AccessKit/accesskit).
- El instalador usa NSIS 3.13 y conserva su licencia `COPYING`. Las DLL del runtime VC x64 se obtienen de la carpeta REDIST del toolset y se incluyen sus versiones y hashes. [NSIS](https://nsis.sourceforge.io/Download) · [Despliegue del runtime de Microsoft](https://learn.microsoft.com/cpp/windows/redistributing-visual-cpp-files).

Procedencia [eframe 0.33.3](https://docs.rs/eframe/0.33.3/eframe/), [Windows SDK de Microsoft](https://www.nuget.org/packages/Microsoft.Windows.SDK.CPP.x64/10.0.26100.3916), [FFmpeg 8.1.2 de Gyan](https://github.com/GyanD/codexffmpeg/releases/tag/8.1.2) y [consideraciones de redistribución de FFmpeg](https://ffmpeg.org/legal.html).

El empaquetador genera el inventario de avisos Rust desde el grafo de Windows bloqueado en `Cargo.lock`. Para crates que no publican archivos de licencia, incluye los textos complementarios de `packaging/rust-notices` con su procedencia. Una dependencia nueva que no aporte un aviso detiene el empaquetado hasta que se revise. La revisión final de redistribución sigue incluida en el QA de publicación.
