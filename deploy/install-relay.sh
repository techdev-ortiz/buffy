#!/usr/bin/env bash
# Instala o actualiza el relay de Buffy en el VPS (Ubuntu 24.04, como root).
#
# Idempotente: se puede ejecutar varias veces sin romper nada.
#   - crea el usuario de sistema `buffy-relay` (sin shell)
#   - instala el binario en /opt/buffy/buffy
#   - crea /etc/buffy/{relay.toml, relay_host_key, keys/buffy.pub, devices/}
#   - instala y arranca el servicio systemd `buffy-relay`
#   - abre el puerto del relay en ufw si ufw está activo
#
# Uso:
#   sudo bash deploy/install-relay.sh [--binary /ruta/buffy] [--version v0.1.0]
#                                     [--port 2222] [--buffy-key "ssh-ed25519 AAAA..."]
#                                     [--no-start]
#
# Si no se pasa --binary, intenta usar ./buffy, /opt/buffy/buffy o descargar
# el binario Linux x86_64 de GitHub Releases:
#   https://github.com/techdev-ortiz/buffy/releases/latest/download/buffy-linux-x86_64

set -Eeuo pipefail

REPO="${BUFFY_REPO:-techdev-ortiz/buffy}"
VERSION="latest"
BINARY=""
PORT="2222"
EXPLICIT_PORT=0
BUFFY_KEY=""
NO_START=0
SERVICE_NAME="buffy-relay"
CONFIG_DIR="/etc/buffy"
CONFIG_FILE="$CONFIG_DIR/relay.toml"
INSTALL_DIR="/opt/buffy"
BIN_PATH="$INSTALL_DIR/buffy"
STATE_DIR="/var/lib/buffy-relay"

usage() {
  awk 'NR > 1 { if ($0 ~ /^set -/) exit; sub(/^# ?/, ""); print }' "$0"
}

log() { printf '[buffy-relay] %s\n' "$*"; }
die() { printf '[buffy-relay] ERROR: %s\n' "$*" >&2; exit 1; }

while [ $# -gt 0 ]; do
  case "$1" in
    --binary) BINARY="${2:?falta la ruta tras --binary}"; shift 2 ;;
    --version) VERSION="${2:?falta la versión tras --version}"; shift 2 ;;
    --port) PORT="${2:?falta el puerto tras --port}"; EXPLICIT_PORT=1; shift 2 ;;
    --buffy-key) BUFFY_KEY="${2:?falta la clave tras --buffy-key}"; shift 2 ;;
    --no-start) NO_START=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) die "opción desconocida: $1 (usa --help)" ;;
  esac
done

[ "$(id -u)" -eq 0 ] || die "ejecuta este script como root (por ejemplo: sudo bash $0)"
case "$PORT" in ''|*[!0-9]*) die "puerto inválido: $PORT" ;; esac
[ "$PORT" -ge 1 ] && [ "$PORT" -le 65535 ] || die "puerto fuera de rango: $PORT"

for cmd in install systemctl useradd id cmp curl; do
  command -v "$cmd" >/dev/null 2>&1 || die "falta el comando '$cmd'. Instálalo (apt-get install -y ...) y vuelve a ejecutar."
done

# 1. Usuario de sistema sin shell y sin login.
if ! id -u buffy-relay >/dev/null 2>&1; then
  log "creando usuario de sistema buffy-relay"
  useradd --system --no-create-home --home-dir "$STATE_DIR" --shell /usr/sbin/nologin buffy-relay
fi

install -d -m 0755 "$INSTALL_DIR"
install -d -m 0700 -o buffy-relay -g buffy-relay "$STATE_DIR"
install -d -m 0750 -o root -g buffy-relay "$CONFIG_DIR" "$CONFIG_DIR/keys" "$CONFIG_DIR/devices"

# 2. Binario.
SRC_BIN=""
TMP_DIR=""
cleanup() { [ -n "${TMP_DIR:-}" ] && rm -rf "$TMP_DIR"; }
trap cleanup EXIT

if [ -n "$BINARY" ]; then
  [ -f "$BINARY" ] || die "no existe el binario indicado: $BINARY"
  SRC_BIN="$BINARY"
elif [ -x "./buffy" ]; then
  SRC_BIN="./buffy"
elif [ -x "$BIN_PATH" ]; then
  SRC_BIN="$BIN_PATH"
else
  TMP_DIR="$(mktemp -d)"
  if [ "$VERSION" = "latest" ]; then
    URL="https://github.com/$REPO/releases/latest/download/buffy-linux-x86_64"
  else
    URL="https://github.com/$REPO/releases/download/$VERSION/buffy-linux-x86_64"
  fi
  log "descargando binario Linux x86_64 desde $URL"
  if ! curl -fsSL --retry 3 -o "$TMP_DIR/buffy" "$URL"; then
    die "no se pudo descargar el binario. Copia el binario al VPS y usa --binary /ruta/buffy, o publica una release en GitHub."
  fi
  SRC_BIN="$TMP_DIR/buffy"
fi

CHANGED=0
if [ "$SRC_BIN" != "$BIN_PATH" ]; then
  install -m 0755 "$SRC_BIN" "$INSTALL_DIR/buffy.new"
  if [ ! -f "$BIN_PATH" ] || ! cmp -s "$INSTALL_DIR/buffy.new" "$BIN_PATH"; then
    mv -f "$INSTALL_DIR/buffy.new" "$BIN_PATH"
    CHANGED=1
    log "binario instalado/actualizado en $BIN_PATH"
  else
    rm -f "$INSTALL_DIR/buffy.new"
    log "el binario no cambió"
  fi
fi
[ -x "$BIN_PATH" ] || die "no quedó un binario ejecutable en $BIN_PATH"

# 3. Configuración, clave del host y clave de Buffy (idempotente).
if [ ! -f "$CONFIG_FILE" ]; then
  log "creando configuración del relay en $CONFIG_FILE"
  "$BIN_PATH" relay init --config "$CONFIG_FILE" --listen "0.0.0.0:$PORT" >/dev/null
  CHANGED=1
elif [ "$EXPLICIT_PORT" -eq 1 ]; then
  "$BIN_PATH" relay init --config "$CONFIG_FILE" --listen "0.0.0.0:$PORT" >/dev/null
  log "puerto de escucha actualizado a 0.0.0.0:$PORT en $CONFIG_FILE"
  CHANGED=1
else
  "$BIN_PATH" relay init --config "$CONFIG_FILE" >/dev/null
fi

if [ -n "$BUFFY_KEY" ]; then
  if [ "$(cat "$CONFIG_DIR/keys/buffy.pub" 2>/dev/null || true)" != "$BUFFY_KEY" ]; then
    printf '%s\n' "$BUFFY_KEY" > "$CONFIG_DIR/keys/buffy.pub"
    CHANGED=1
    log "clave de Buffy actualizada en $CONFIG_DIR/keys/buffy.pub"
  fi
fi

# Permisos: el relay solo lee la configuración y las claves.
chown -R root:buffy-relay "$CONFIG_DIR"
find "$CONFIG_DIR" -type d -exec chmod 0750 {} +
find "$CONFIG_DIR" -type f -exec chmod 0640 {} +
chmod 0640 "$CONFIG_DIR/relay.toml"
# La clave privada del host nunca debe ser legible por otros.
chmod 0640 "$CONFIG_DIR/relay_host_key"

# 4. Unidad systemd.
UNIT_FILE="/etc/systemd/system/$SERVICE_NAME.service"
TMP_UNIT="$(mktemp)"
cat > "$TMP_UNIT" <<EOF
[Unit]
Description=Relay SSH de Buffy (tunel inverso para dispositivos)
Documentation=file://$INSTALL_DIR
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=buffy-relay
Group=buffy-relay
ExecStart=$BIN_PATH relay run --config $CONFIG_FILE
Restart=always
RestartSec=3
Environment=RUST_LOG=info
NoNewPrivileges=true
ProtectSystem=strict
ProtectHome=true
PrivateTmp=true
PrivateDevices=true
ProtectKernelTunables=true
ProtectControlGroups=true
RestrictAddressFamilies=AF_INET AF_INET6
ReadWritePaths=$STATE_DIR
CapabilityBoundingSet=
AmbientCapabilities=
LimitNOFILE=4096

[Install]
WantedBy=multi-user.target
EOF

if [ ! -f "$UNIT_FILE" ] || ! cmp -s "$TMP_UNIT" "$UNIT_FILE"; then
  install -m 0644 "$TMP_UNIT" "$UNIT_FILE"
  systemctl daemon-reload
  CHANGED=1
  log "unidad systemd instalada/actualizada: $UNIT_FILE"
fi
rm -f "$TMP_UNIT"

# 5. Firewall (solo si ufw está activo; no toca Docker ni Zoraxy).
if command -v ufw >/dev/null 2>&1 && ufw status 2>/dev/null | grep -q "Status: active"; then
  if ! ufw status 2>/dev/null | grep -Eq "^$PORT/tcp[[:space:]]+ALLOW"; then
    ufw allow "$PORT"/tcp comment 'buffy relay' >/dev/null
    log "ufw: puerto $PORT/tcp abierto"
  fi
fi

# 6. Arranque / reinicio.
if [ "$NO_START" -eq 0 ]; then
  systemctl enable "$SERVICE_NAME" >/dev/null
  if [ "$CHANGED" -eq 1 ] || ! systemctl is-active --quiet "$SERVICE_NAME"; then
    systemctl restart "$SERVICE_NAME"
    log "servicio $SERVICE_NAME reiniciado"
  else
    log "servicio $SERVICE_NAME ya estaba activo y sin cambios"
  fi
  sleep 1
  if systemctl is-active --quiet "$SERVICE_NAME"; then
    log "servicio activo"
  else
    systemctl status "$SERVICE_NAME" --no-pager || true
    die "el servicio no arrancó. Revisa: journalctl -u $SERVICE_NAME -n 50 --no-pager"
  fi
else
  log "--no-start: no se arranca el servicio"
fi

# 7. Resumen.
echo
log "=== Relay de Buffy instalado ==="
"$BIN_PATH" relay keys --config "$CONFIG_FILE" || true
echo
log "Escucha SSH en: 0.0.0.0:$PORT (solo clave pública; sin shell ni reenvío de puertos)"
log "Logs:          journalctl -u $SERVICE_NAME -f"
log "Estado:        systemctl status $SERVICE_NAME"
echo
log "Autorizar un dispositivo (con la clave pública que muestra 'buffy key' en el dispositivo):"
log "  $BIN_PATH relay authorize --config $CONFIG_FILE --name <nombre> --key \"ssh-ed25519 AAAA...\""
log "Revocar un dispositivo:"
log "  $BIN_PATH relay revoke --config $CONFIG_FILE --name <nombre>"
echo
log "Buffy se conecta como usuario SSH 'buffy' con su clave privada (la pública ya está en $CONFIG_DIR/keys/buffy.pub)."
log "Recuerda abrir $PORT/tcp en el firewall del proveedor si tu VPS lo filtra fuera de ufw."
