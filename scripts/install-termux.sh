#!/data/data/com.termux/files/usr/bin/bash
# Instalador de Buffy para Termux (Android aarch64).
#
# Uso, dentro de Termux:
#   bash scripts/install-termux.sh [--binary /ruta/buffy] [--version v0.1.0]
#                                  [--name pixel] [--no-autostart]
#
# - Descarga el binario `buffy-android-aarch64` de GitHub Releases (o usa --binary).
# - Lo instala en $PREFIX/bin/buffy.
# - Pide permiso de almacenamiento de Android si aún no está concedido.
# - Si no se pasa --no-autostart, deja un script en ~/.termux/boot/buffy para
#   Termux:Boot (arranque automático tras reiniciar el teléfono).
#
# Nota: el binario para Termux se puede compilar también dentro de Termux:
#   pkg install -y rust clang binutils && cargo build --release --bin buffy

set -euo pipefail

REPO="${BUFFY_REPO:-techdev-ortiz/buffy}"
VERSION="latest"
BINARY=""
NAME=""
NO_AUTOSTART=0

PREFIX="${PREFIX:-/data/data/com.termux/files/usr}"
HOME_DIR="${HOME:-/data/data/com.termux/files/home}"
BIN_DIR="$PREFIX/bin"
CONFIG_DIR="$HOME_DIR/.config/buffy"

log() { printf '[buffy-termux] %s\n' "$*"; }
die() { printf '[buffy-termux] ERROR: %s\n' "$*" >&2; exit 1; }

while [ $# -gt 0 ]; do
  case "$1" in
    --binary) BINARY="${2:?falta la ruta tras --binary}"; shift 2 ;;
    --version) VERSION="${2:?falta la versión tras --version}"; shift 2 ;;
    --name) NAME="${2:?falta el nombre tras --name}"; shift 2 ;;
    --no-autostart) NO_AUTOSTART=1; shift ;;
    -h|--help) awk 'NR > 1 { if ($0 ~ /^set -/) exit; sub(/^# ?/, ""); print }' "$0"; exit 0 ;;
    *) die "opción desconocida: $1" ;;
  esac
done

[ -d "$PREFIX" ] || die "esto no parece Termux (no existe $PREFIX)"
ARCH="$(uname -m)"
[ "$ARCH" = "aarch64" ] || [ "$ARCH" = "arm64" ] || die "este instalador es para Android aarch64 (detectado: $ARCH)"

install -d -m 0755 "$BIN_DIR"

if [ -n "$BINARY" ]; then
  [ -f "$BINARY" ] || die "no existe el binario indicado: $BINARY"
  install -m 0755 "$BINARY" "$BIN_DIR/buffy"
else
  command -v curl >/dev/null 2>&1 || die "falta curl. Ejecuta: pkg install -y curl"
  TMP_DIR="$(mktemp -d)"
  trap 'rm -rf "$TMP_DIR"' EXIT
  if [ "$VERSION" = "latest" ]; then
    URL="https://github.com/$REPO/releases/latest/download/buffy-android-aarch64"
  else
    URL="https://github.com/$REPO/releases/download/$VERSION/buffy-android-aarch64"
  fi
  log "descargando $URL"
  if ! curl -fL --retry 3 -o "$TMP_DIR/buffy" "$URL"; then
    die "no se pudo descargar el binario. Opciones: compilar en Termux con 'pkg install -y rust clang binutils && cargo build --release --bin buffy' o pasar --binary /ruta/buffy."
  fi
  install -m 0755 "$TMP_DIR/buffy" "$BIN_DIR/buffy"
fi

chmod 0755 "$BIN_DIR/buffy"
log "binario instalado en $BIN_DIR/buffy"

# Permiso de almacenamiento de Android (necesario para /sdcard/Telegram/Buffy).
if [ ! -d "$HOME_DIR/storage/shared" ] && command -v termux-setup-storage >/dev/null 2>&1; then
  log "solicitando permiso de almacenamiento de Android (acepta el diálogo)..."
  termux-setup-storage || true
fi

# Configuración inicial del dispositivo (crea config.toml e identidad).
install -d -m 0700 "$CONFIG_DIR"
if [ -n "$NAME" ]; then
  "$BIN_DIR/buffy" key --name "$NAME" >/dev/null
else
  "$BIN_DIR/buffy" key >/dev/null
fi

# Autostart con Termux:Boot.
BOOT_DIR="$HOME_DIR/.termux/boot"
if [ "$NO_AUTOSTART" -eq 0 ]; then
  install -d -m 0700 "$BOOT_DIR"
  cat > "$BOOT_DIR/buffy" <<'EOS'
#!/data/data/com.termux/files/usr/bin/sh
# Arranque automático de Buffy (Termux:Boot).
# Termux:Boot debe estar instalado y abierto al menos una vez.
termux-wake-lock 2>/dev/null || true
export PATH="$PREFIX/bin:$PATH"
exec "$PREFIX/bin/buffy" connect >> "$HOME/.buffy.log" 2>&1
EOS
  chmod 0700 "$BOOT_DIR/buffy"
  log "autostart instalado en $BOOT_DIR/buffy (requiere la app Termux:Boot de F-Droid, abierta al menos una vez)"
fi

echo
"$BIN_DIR/buffy" key
echo
log "Siguientes pasos:"
log "  1. Envía la línea 'Clave pública' a Alejandro/Buffy para que la autorice en el VPS"
log "     (o ejecuta en el VPS: buffy relay authorize --config /etc/buffy/relay.toml --name <nombre> --key \"<clave>\")."
log "  2. Arranca el agente ahora:  buffy"
log "     (déjalo en segundo plano; con Termux:Boot arrancará solo tras reiniciar)."
log "  3. Desactiva la optimización de batería para Termux en Ajustes de Android (recomendado)."
log "  4. Telegram: buffy telegram login --api-id ... --api-hash ... --phone +34..."
