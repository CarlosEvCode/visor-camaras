#!/usr/bin/env bash
# Quita el programa. La cámara vinculada, las fotos y los videos se quedan.
set -euo pipefail
datos="${XDG_DATA_HOME:-$HOME/.local/share}"
rm -f "$HOME/.local/bin/visor-camaras" "$datos/applications/visor-camaras.desktop"
rm -f "$datos"/icons/hicolor/*/apps/visor-camaras.png "$datos/icons/hicolor/scalable/apps/visor-camaras.svg"
rm -rf "$HOME/.local/lib/visor-camaras"
gtk-update-icon-cache -qtf "$datos/icons/hicolor" >/dev/null 2>&1 || true
echo "El visor se quitó. La cámara sigue vinculada en ~/.config/camara"
