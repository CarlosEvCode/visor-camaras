# Visor de cámaras

Visor nativo para Linux: Rust, GPUI y libavcodec.

- `crates/camaras-core`: conexión (Hopeway por RTSP), separación de lentes, decodificación y búsqueda en la red. Sin interfaz.
- `crates/app`: ventana en GPUI.

```sh
cargo run --release -p visor-camaras            # HD; con `-- --sd`, SD
cargo test -p camaras-core
```

Lee la cámara y su clave de `~/.config/camara/hd.m3u`, y su identificador (para los controles) de `~/.config/camara/id`. No subir esos archivos a ningún repositorio.

Las fotos se guardan en `Camaras`, dentro de la carpeta de imágenes, y las grabaciones en `Camaras`, dentro de la de videos: un archivo por lente, sin recomprimir.

Necesita `ffmpeg` y `libpulse`. Para probar la ventana desde un guion: `--features driver,gpui-kit/driver-in-release` y `GPUI_KIT_DRIVER=stdin`.

## Instalar en otra computadora

Con Arch u Omarchy al día (usa el ffmpeg del sistema) y en la misma red que la cámara:

```sh
curl -fsSL https://github.com/CarlosEvCode/visor-camaras/releases/latest/download/instalar.sh | bash
```

Al final pide el código de la cámara, que se obtiene en la PC que ya funciona con `visor-camaras exportar`. También se puede poner después con `visor-camaras importar`. El código lleva la clave: es como una contraseña.

Repetir el comando actualiza. Para quitarlo: `~/.local/lib/visor-camaras/desinstalar.sh`.

## Publicar una versión

Subir `version` en `Cargo.toml`, ejecutar `instalador/empaquetar.sh` y crear aquí un release `vX.Y.Z` con lo que queda en `dist/`.

## Aviso

Proyecto personal e independiente, sin relación con Hopeway ni con el fabricante de las cámaras; los nombres son de sus dueños. Se hizo observando el tráfico de una cámara propia, para poder usarla desde Linux. Necesita la clave de la cámara: sirve solo para las que ya son tuyas.
