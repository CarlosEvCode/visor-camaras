#!/usr/bin/env bash
# Arma en dist/ lo que se publica: el paquete, pc.txt y el instalador suelto.
# Se compila en Arch, no en GitHub: el programa usa el ffmpeg del sistema.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

# Sin las rutas personales de esta PC dentro del programa.
export RUSTFLAGS="--remap-path-prefix=$HOME=/casa"
export CFLAGS="${CFLAGS:-} -ffile-prefix-map=$HOME=/casa"
cargo build --release --locked -p visor-camaras --target-dir target/paquete
binario=target/paquete/release/visor-camaras
version="$("$binario" --version | sed 's/^Visor de cámaras //')"
archivo="visor-camaras-$version-linux.tar.gz"

rm -rf dist
mkdir -p dist/visor-camaras
cp -r instalador/instalar.sh instalador/desinstalar.sh instalador/iconos dist/visor-camaras/
install -m 755 "$binario" dist/visor-camaras/visor-camaras
strip dist/visor-camaras/visor-camaras
chmod 755 dist/visor-camaras/*.sh

# Nada privado sale de aquí.
for archivo_privado in "$HOME/.config/camara/hd.m3u" "$HOME/.config/camara/id"; do
    [ -e "$archivo_privado" ] || continue
    secreto="$(sed -E 's#.*/##; s/_[01]$//' "$archivo_privado" | tail -n 1)"
    if [ -n "$secreto" ] && command grep -raqiF -- "$secreto" dist/visor-camaras; then
        echo "El paquete contiene datos de la cámara; no se publica." >&2
        exit 1
    fi
done

tar -czf "dist/$archivo" -C dist --owner=0 --group=0 visor-camaras
rm -rf dist/visor-camaras
cp instalador/instalar.sh dist/instalar.sh
{
    echo "version=$version"
    echo "archivo=$archivo"
    echo "sha256=$(sha256sum "dist/$archivo" | cut -d ' ' -f 1)"
} >dist/pc.txt
cat dist/pc.txt
