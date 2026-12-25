# El relay de Buffy en el VPS

Este documento describe cómo queda configurado el relay en el VPS de Alejandro (`185.93.69.221`, Ubuntu 24.04) cuando se ejecuta `deploy/install-relay.sh` como root, y por qué está diseñado así.

## Por qué un relay propio y no túneles OpenSSH

La alternativa clásica sería un `sshd` con `AllowTcpForwarding` y un puerto por dispositivo, o un usuario restringido con `authorized_keys` por dispositivo. Este proyecto usa un servidor SSH propio (`buffy relay run`, escrito con `russh`) porque:

- **Un solo puerto** (`2222/tcp`) atiende a todos los dispositivos; no hay que asignar un puerto a cada uno ni tocar el `sshd` del sistema (el puerto 22 y la configuración de OpenSSH quedan intactos, y también Docker/Zoraxy).
- **Superficie mínima**: el relay no ofrece shell, ni `exec`, ni `pty`, ni reenvío de puertos, ni SFTP propio. Solo entiende tres subsistemas internos (`buffy-device@buffy`, `buffy-connect@buffy`, `buffy-list@buffy`). Cualquier otra petición se rechaza.
- **Autenticación solo por clave pública Ed25519**; no hay contraseñas.
- **Doble control**: el relay decide qué controladores pueden entrar (`/etc/buffy/keys/buffy.pub`) y qué dispositivos pueden registrarse (`/etc/buffy/devices/<nombre>.pub`). Además, cada dispositivo decide qué claves de Buffy acepta (`buffy_keys` en su `config.toml`, por defecto la incrustada).
- **Multiplexor**: el relay empareja cada petición de Buffy con el dispositivo pedido. Si el dispositivo no está conectado, responde un error claro y no deja la conexión colgada.

Flujo interno (protocolo en `src/protocol.rs`):

1. El agente abre una sesión SSH como `device:<nombre>` y pide el subsistema `buffy-device@buffy`. Envía una línea JSON `Registration { device, platform, version, controller_keys: [huellas SHA256], identity_fingerprint }`. El relay responde `Ack { ok }` y guarda la sesión en memoria (dispositivo, canal SSH, claves aceptadas). No se escribe nada en disco por registro.
2. Buffy abre una sesión SSH como `buffy` y pide `buffy-list@buffy`: recibe la lista de dispositivos conectados con su tiempo de conexión.
3. Buffy pide `buffy-connect@buffy` y envía `OpenRequest { device, service, command, cwd, env, args }`. El relay comprueba que la huella de la clave con la que Buffy se autenticó está en la lista `controller_keys` que envió el dispositivo; si no, responde `ConnectReply { ok: false, error }`. Si sí, abre un canal de sesión hacia el agente, le envía `DeviceOpen { service, command, cwd, env, args }` como línea JSON, responde `ConnectReply { ok: true }` a Buffy y conecta ambos flujos byte a byte.
4. Dentro de ese flujo, el dispositivo habla:
   - `exec`/`shell`: tramas `Frame` (longitud u32 BE + MessagePack) con `Stdin`, `Eof`, `Stdout`, `Stderr`, `Exit` y `Error`.
   - `sftp`: SFTP v3 estándar (lo sirve `russh-sftp` en el dispositivo sobre el mismo flujo).
   - `telegram`: las mismas tramas que `exec`, con la salida y la entrada de `buffy telegram ...`.

Las líneas JSON se leen byte a byte para no consumir de más el flujo (importante antes del SFTP).

## Layout en el VPS

```
/opt/buffy/buffy                    binario Linux x86_64 (root:root, 0755)
/etc/buffy/relay.toml               configuración del relay (root:buffy-relay, 0640)
/etc/buffy/relay_host_key           clave privada Ed25519 del host (root:buffy-relay, 0640)
/etc/buffy/keys/buffy.pub           claves públicas de Buffy controladora (0640)
/etc/buffy/devices/<nombre>.pub     claves públicas de cada dispositivo (0640)
/var/lib/buffy-relay/               directorio de estado del servicio (buffy-relay, 0700)
/etc/systemd/system/buffy-relay.service
```

Usuario de sistema: `buffy-relay` (`/usr/sbin/nologin`, sin home; solo pertenece a su grupo). El servicio systemd corre como `buffy-relay:buffy-relay`, sin capabilities, con `ProtectSystem=strict`, `ProtectHome=true`, `PrivateTmp=true`, `NoNewPrivileges=true` y `RestrictAddressFamilies=AF_INET AF_INET6`.

### `/etc/buffy/relay.toml`

```toml
listen = "0.0.0.0:2222"
host_key = "/etc/buffy/relay_host_key"
buffy_keys = "/etc/buffy/keys/buffy.pub"
devices_dir = "/etc/buffy/devices"
```

Las rutas relativas se resuelven respecto al directorio del archivo. `deploy/install-relay.sh` crea este archivo con `buffy relay init` si no existe; si existe, no lo pisa salvo que se pase `--port` explícitamente.

### Claves

- **Host del relay** (`/etc/buffy/relay_host_key`): se genera una sola vez con `buffy relay init` y no se regenera en reinstalaciones. Su huella se ve con `buffy relay keys --config /etc/buffy/relay.toml`. Los dispositivos la aprenden en la primera conexión (TOFU) y se niegan a reconectar si cambia.
- **Buffy controladora** (`/etc/buffy/keys/buffy.pub`): al crear el archivo, `buffy relay init` escribe la clave pública incrustada de Buffy (`ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIHhSHoGQ5nV5QsRo8Y+t1G/RDQxTnNnpXi8LkHfb6gFv buffy-devices-control`). Se puede sustituir con `install-relay.sh --buffy-key "ssh-ed25519 AAAA... comentario"`. Formato `authorized_keys`; se admiten opciones delante de la clave. Se relee en cada conexión.
- **Dispositivos** (`/etc/buffy/devices/<nombre>.pub`): una o más líneas `authorized_keys` por dispositivo. Se gestionan con `buffy relay authorize` y `buffy relay revoke`. El nombre del archivo debe ser igual al nombre que el dispositivo usa como usuario (`device:<nombre>`). Se releen en cada conexión.

No hay ningún otro mecanismo de autenticación: contraseñas, teclados interactivos y usuarios distintos de `buffy` o `device:<nombre>` se rechazan.

## Instalación y operación

```bash
# En el VPS, como root (lo ejecuta Buffy por SSH)
bash /tmp/install-relay.sh --binary /tmp/buffy
# o, si hay release publicada:
bash /tmp/install-relay.sh --version v0.1.0
```

El script es idempotente: si se repite con los mismos datos no cambia la configuración ni la clave del host, y solo reinicia el servicio si cambió el binario o la unidad. Si el binario no cambia y el servicio está activo, lo deja como está.

Operaciones habituales:

```bash
systemctl status buffy-relay
systemctl restart buffy-relay
journalctl -u buffy-relay -f

# Autorizar / revocar dispositivos
/opt/buffy/buffy relay authorize --config /etc/buffy/relay.toml --name pixel --key "ssh-ed25519 AAAA... pixel"
/opt/buffy/buffy relay revoke    --config /etc/buffy/relay.toml --name pixel
/opt/buffy/buffy relay keys      --config /etc/buffy/relay.toml

# Comprobar el puerto
ss -ltnp | grep 2222
```

Firewall: el script añade `ufw allow 2222/tcp comment 'buffy relay'` solo si `ufw` está activo. Si el proveedor del VPS tiene un firewall externo (panel web), hay que abrir `2222/tcp` allí también.

### Actualizar el relay

1. Subir el nuevo binario (o dejar que el script lo descargue con `--version vX.Y.Z`).
2. Ejecutar de nuevo `deploy/install-relay.sh`; detecta el binario nuevo, lo sustituye y reinicia el servicio. Los dispositivos se reconectan solos (backoff exponencial).

## Alternativa con Docker (opcional)

El método recomendado es systemd, que es lo que instala el script. Si se prefiere Docker (ya presente en el VPS), el relay es un único proceso sin dependencias externas:

```dockerfile
FROM debian:bookworm-slim
COPY buffy-linux-x86_64 /usr/local/bin/buffy
RUN useradd --system --no-create-home --shell /usr/sbin/nologin buffy-relay
COPY etc/ /etc/buffy/
USER buffy-relay
EXPOSE 2222
ENTRYPOINT ["/usr/local/bin/buffy", "relay", "run", "--config", "/etc/buffy/relay.toml"]
```

```bash
docker build -t buffy-relay .
docker run -d --name buffy-relay --restart unless-stopped \
  -p 2222:2222 \
  -v /etc/buffy:/etc/buffy:ro \
  buffy-relay
```

Con Docker, `/etc/buffy` debe ser legible por el usuario `buffy-relay` del contenedor (los archivos son 0640 de `root:buffy-relay`; ajusta el UID/GID del contenedor o los permisos) y la clave privada del host debe ser legible por ese usuario. Si usas Docker, no hace falta el servicio systemd; no ejecutes ambos a la vez sobre el mismo puerto.

## Nota sobre `sshd` del sistema

No hay que cambiar nada en `/etc/ssh/sshd_config`. El relay es un servidor SSH independiente en el puerto 2222. Si en el futuro se quisiera exponer el relay en el puerto 22, habría que mover antes el `sshd` del sistema; no es necesario y no se recomienda.
