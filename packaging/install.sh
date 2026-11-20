#!/usr/bin/env bash
# Установка/удаление пользовательских файлов YaMusic (без sudo).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN_SRC="${YAMUSIC_BIN:-$ROOT/target/release/yamusic-desktop}"
BIN_DIR="${HOME}/.local/bin"
BIN_DST="$BIN_DIR/yamusic-desktop"
DATA_HOME="${XDG_DATA_HOME:-$HOME/.local/share}"
APPS_DIR="$DATA_HOME/applications"
DESKTOP_DST="$APPS_DIR/yamusic.desktop"
ICONS_ROOT="$DATA_HOME/icons/hicolor"
AUTOSTART="$HOME/.config/autostart/yamusic-desktop.desktop"
STAMP="$(date +%Y%m%d-%H%M%S)"

# Резервная копия только если содержимое реально меняется.
backup() {
    local dst="$1" src="$2"
    if [ -f "$dst" ] && ! cmp -s "$dst" "$src"; then
        cp -p "$dst" "$dst.bak-$STAMP"
        echo "  backup: $dst.bak-$STAMP"
    fi
}

install_all() {
    if [ ! -x "$BIN_SRC" ]; then
        echo "Нет бинарника: $BIN_SRC" >&2
        echo "Соберите: cargo build --release -p yamusic-desktop" >&2
        exit 1
    fi

    mkdir -p "$BIN_DIR" "$APPS_DIR" "$ICONS_ROOT"
    backup "$BIN_DST" "$BIN_SRC"
    backup "$DESKTOP_DST" "$ROOT/packaging/yamusic.desktop"
    install -m 755 "$BIN_SRC" "$BIN_DST"
    install -m 644 "$ROOT/packaging/yamusic.desktop" "$DESKTOP_DST"
    echo "  binary:  $BIN_DST"
    echo "  desktop: $DESKTOP_DST"

    for png in "$ROOT"/packaging/icons/yamusic-*.png; do
        [ -e "$png" ] || continue
        size="$(basename "$png" .png | cut -d- -f2)"
        dir="$ICONS_ROOT/${size}x${size}/apps"
        mkdir -p "$dir"
        backup "$dir/yamusic.png" "$png"
        install -m 644 "$png" "$dir/yamusic.png"
        echo "  icon:    $dir/yamusic.png"
    done

    if command -v desktop-file-validate >/dev/null 2>&1; then
        desktop-file-validate "$DESKTOP_DST" && echo "  validate: ok"
    fi
    if command -v gtk-update-icon-cache >/dev/null 2>&1; then
        gtk-update-icon-cache -f -t "$ICONS_ROOT" >/dev/null 2>&1 || true
    fi

    echo "Готово. Автозапуск включается в настройках плеера."
}

uninstall_all() {
    rm -f "$DESKTOP_DST" && echo "  removed: $DESKTOP_DST"

    for png in "$ROOT"/packaging/icons/yamusic-*.png; do
        [ -e "$png" ] || continue
        size="$(basename "$png" .png | cut -d- -f2)"
        rm -f "$ICONS_ROOT/${size}x${size}/apps/yamusic.png"
        echo "  removed: $ICONS_ROOT/${size}x${size}/apps/yamusic.png"
    done

    # Свой файл автозапуска убираем; чужие не трогаем.
    if [ -f "$AUTOSTART" ] && grep -q "yamusic-desktop" "$AUTOSTART"; then
        rm -f "$AUTOSTART"
        echo "  removed: $AUTOSTART"
    fi

    echo "Бинарник оставлен: $BIN_DST (удалите вручную, если не нужен)."
}

case "${1:-install}" in
    install) install_all ;;
    --uninstall|uninstall) uninstall_all ;;
    *)
        echo "Использование: $0 [install|--uninstall]" >&2
        exit 2
        ;;
esac
