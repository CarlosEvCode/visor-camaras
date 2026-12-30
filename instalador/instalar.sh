#!/usr/bin/env bash
# Instala o actualiza el visor para el usuario actual, sin tocar su cámara.
# Junto al programa lo instala; suelto, primero descarga la última versión.
set -euo pipefail

descargas="${VISOR_DESCARGAS:-https://github.com/CarlosEvCode/visor-camaras/releases/latest/download}"
aqui="$(cd "$(dirname "${BASH_SOURCE[0]:-.}")" && pwd)"
datos="${XDG_DATA_HOME:-$HOME/.local/share}"
programa="$HOME/.local/lib/visor-camaras"

decir() { printf '%s\n' "$*"; }
fallar() { printf '\nNo se instaló: %s\n' "$*" >&2; exit 1; }

descargar() {
    local archivo suma
    # Global: se borra al salir, cuando la función ya terminó.
    temporal="$(mktemp -d)"
    trap 'rm -rf "$temporal"' EXIT
    decir "Buscando la última versión…"
    curl -fsSL --retry 2 -o "$temporal/pc.txt" "$descargas/pc.txt" || fallar "no se pudo descargar. Revisa el internet."
    archivo="$(sed -n 's/^archivo=//p' "$temporal/pc.txt")"
    suma="$(sed -n 's/^sha256=//p' "$temporal/pc.txt")"
    [[ "$archivo" =~ ^visor-camaras-[0-9.]+-linux\.tar\.gz$ && "$suma" =~ ^[0-9a-f]{64}$ ]] || fallar "la descarga no es válida."
    decir "Descargando $archivo…"
    curl -fL --retry 2 --progress-bar -o "$temporal/$archivo" "$descargas/$archivo" || fallar "se cortó la descarga."
    (cd "$temporal" && printf '%s  %s\n' "$suma" "$archivo" | sha256sum --check --quiet) || fallar "la descarga llegó dañada. Inténtalo otra vez."
    tar -xzf "$temporal/$archivo" -C "$temporal"
    bash "$temporal/visor-camaras/instalar.sh"
}

revisar() {
    local faltan
    faltan="$(ldd "$aqui/visor-camaras" 2>&1 | grep -E 'not found|no encontrad' || true)"
    if [ -n "$faltan" ]; then
        decir "Falta esto en el sistema:" "$faltan"
        fallar "actualiza el sistema (en Omarchy: omarchy update) e instala: sudo pacman -S --needed ffmpeg libpulse libxkbcommon libxkbcommon-x11 libxcb"
    fi
    "$aqui/visor-camaras" --version >/dev/null || fallar "el programa no funciona en esta PC."
    if ! compgen -G "/usr/share/vulkan/icd.d/*.json" >/dev/null && ! compgen -G "/etc/vulkan/icd.d/*.json" >/dev/null; then
        decir "AVISO: no se encontró Vulkan y la ventana no abrirá." \
            "  Con gráfica Intel: sudo pacman -S --needed vulkan-icd-loader vulkan-intel"
    fi
}

copiar() {
    local tamano icono
    mkdir -p "$programa" "$HOME/.local/bin" "$datos/applications" "$datos/icons/hicolor/scalable/apps"
    install -m 755 "$aqui/visor-camaras" "$programa/visor-camaras.nuevo"
    mv -f "$programa/visor-camaras.nuevo" "$programa/visor-camaras"
    install -m 755 "$aqui/desinstalar.sh" "$programa/desinstalar.sh"
    ln -sfn "$programa/visor-camaras" "$HOME/.local/bin/visor-camaras"
    for icono in "$aqui"/iconos/*.png; do
        tamano="$(basename "$icono" .png)"
        install -Dm 644 "$icono" "$datos/icons/hicolor/${tamano}x${tamano}/apps/visor-camaras.png"
    done
    install -m 644 "$aqui/iconos/visor-camaras.svg" "$datos/icons/hicolor/scalable/apps/visor-camaras.svg"
    cat >"$datos/applications/visor-camaras.desktop" <<FIN
[Desktop Entry]
Type=Application
Name=Visor de cámaras
Comment=Ver y controlar la cámara de la red
Exec="$programa/visor-camaras"
Icon=visor-camaras
Terminal=false
Categories=AudioVideo;Video;
Keywords=camara;cámara;vigilancia;hopeway;
StartupWMClass=visor-camaras
StartupNotify=true
FIN
    # Solo aceleran que aparezca en el menú; no todos los escritorios los tienen.
    touch "$datos/icons/hicolor"
    gtk-update-icon-cache -qtf "$datos/icons/hicolor" >/dev/null 2>&1 || true
    update-desktop-database -q "$datos/applications" >/dev/null 2>&1 || true
}

vincular() {
    [ ! -e "$HOME/.config/camara/hd.m3u" ] || return 0
    # Con curl | bash la entrada es el guion: se pregunta a la terminal.
    if { true </dev/tty; } 2>/dev/null; then
        decir "" "Falta vincular la cámara. En la otra PC ejecuta: visor-camaras exportar"
        "$programa/visor-camaras" importar </dev/tty && return 0
    fi
    decir "Cuando tengas el código, vincula la cámara con: ~/.local/bin/visor-camaras importar"
}

# Todo dentro de una función: si la descarga del guion se corta, no hace nada.
principal() {
    [ "$(id -u)" -ne 0 ] || fallar "ejecútalo con tu usuario normal, sin sudo."
    [ "$(uname -m)" = x86_64 ] || fallar "esta PC no es de 64 bits x86."
    if [ ! -x "$aqui/visor-camaras" ] || [ ! -d "$aqui/iconos" ]; then
        descargar
        return
    fi
    revisar
    copiar
    decir "Instalado: $("$programa/visor-camaras" --version). Está en el menú de aplicaciones."
    vincular
}
principal
