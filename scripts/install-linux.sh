#!/usr/bin/env bash
# Instalador para Linux x86_64 (sin administrador): instala el binario en
# ~/.local/bin y un servicio systemd de USUARIO para que el agente arranque
# al iniciar sesión.
#
# Uso:
#   bash scripts/install-linux.sh [--binary /ruta/buffy] [--version v0.1.0] [--name pc] [--no-service]
#
# No usa sudo. Para que arranque sin sesión iniciada (tras reiniciar), un
# administrador tendría que ejecutar: loginctl enable-linger <usuario>

set -euo pipefail

REPO="${BUFFY_REPO:-techdev-ortiz/buffy}"
VERSION="latest"
BINARY=""
NAME=""
NO_SERVICE=0

log() { printf '[buffy-linux] %s\n' "$*"; }
die() { printf '[buffy-linux] ERROR: %s\n' "$*" >&2; exit 1; }

while [ $# -gt 0 ]; do
  case "$1" in
    --binary) BINARY="${2:?falta la ruta tras --binary}"; shift 2 ;;
    --version) VERSION="${2:?falta la versión tras --version}"; shift 2 ;;
    --name) NAME="${2:?falta el nombre tras --name}"; shift 2 ;;
    --no-service) NO_SERVICE=1; shift ;;
    -h|--help) awk 'NR > 1 { if ($0 ~ /^set -/) exit; sub(/^# ?/, ""); print }' "$0"; exit 0 ;;
    *) die "opción desconocida: $1" ;;
  esac
done

[ "$(uname -s)" = "Linux" ] || die "este instalador es para Linux"
case "$(uname -m)" in x86_64|amd64) ;; *) die "este instalador es para Linux x86_64 (detectado: $(uname -m))" ;; esac

BIN_DIR="$HOME/.local/bin"
BIN_PATH="$BIN_DIR/buffy"
install -d -m 0755 "$BIN_DIR"

if [ -n "$BINARY" ]; then
  [ -f "$BINARY" ] || die "no existe el binario indicado: $BINARY"
  install -m 0755 "$BINARY" "$BIN_PATH"
else
  command -v curl >/dev/null 2>&1 || die "falta curl"
  TMP_DIR="$(mktemp -d)"
  trap 'rm -rf "$TMP_DIR"' EXIT
  if [ "$VERSION" = "latest" ]; then
    URL="https://github.com/$REPO/releases/latest/download/buffy-linux-x86_64"
  else
    URL="https://github.com/$REPO/releases/download/$VERSION/buffy-linux-x86_64"
  fi
  log "descargando $URL"
  curl -fL --retry 3 -o "$TMP_DIR/buffy" "$URL" || die "no se pudo descargar. Compila con 'cargo build --release --bin buffy' o usa --binary."
  install -m 0755 "$TMP_DIR/buffy" "$BIN_PATH"
fi
log "binario instalado en $BIN_PATH"

# Configuración inicial (crea config.toml e identidad si no existen).
if [ -n "$NAME" ]; then
  "$BIN_PATH" key --name "$NAME" >/dev/null
else
  "$BIN_PATH" key >/dev/null
fi

case ":$PATH:" in
  *":$BIN_DIR:"*) ;;
  *) log "AVISO: $BIN_DIR no está en PATH. Añade: export PATH=\"\$HOME/.local/bin:\$PATH\"" ;;
esac

if [ "$NO_SERVICE" -eq 0 ] && command -v systemctl >/dev/null 2>&1; then
  UNIT_DIR="$HOME/.config/systemd/user"
  install -d -m 0755 "$UNIT_DIR"
  cat > "$UNIT_DIR/buffy.service" <<EOF
[Unit]
Description=Buffy (agente del dispositivo)
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
ExecStart=$BIN_PATH connect
Restart=always
RestartSec=5
Environment=RUST_LOG=info

[Install]
WantedBy=default.target
EOF
  if systemctl --user daemon-reload 2>/dev/null && systemctl --user enable --now buffy.service 2>/dev/null; then
    log "servicio de usuario buffy.service activo (arranca al iniciar sesión)"
    log "Para arrancar también tras reiniciar sin sesión: sudo loginctl enable-linger $USER (requiere administrador)"
  else
    log "AVISO: no se pudo activar systemd de usuario. Arranca manualmente con: $BIN_PATH"
  fi
fi

echo
"$BIN_PATH" key
echo
log "Siguientes pasos:"
log "  1. Autoriza en el VPS la 'Clave pública' de arriba:"
log "     buffy relay authorize --config /etc/buffy/relay.toml --name <nombre> --key \"<clave>\""
log "  2. Arranca el agente:  $BIN_PATH    (o: systemctl --user start buffy)"
