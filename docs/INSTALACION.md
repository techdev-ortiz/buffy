# Instalación y operación

Guía para dejar funcionando el relay en el VPS y el agente en cada dispositivo de Alejandro. El detalle del relay está en [RELAY.md](RELAY.md); el uso de Telegram, en [TELEGRAM.md](TELEGRAM.md).

Los binarios se publican en GitHub Releases (`.github/workflows/release.yml`):

| Plataforma | Asset | Instalador |
|---|---|---|
| Linux x86_64 | `buffy-linux-x86_64` | `scripts/install-linux.sh` |
| Windows 11 x86_64 | `buffy-windows-x86_64.exe` (y `.zip`) | manual (abajo) |
| Android aarch64 (Termux) | `buffy-android-aarch64` | `scripts/install-termux.sh` |

Si aún no hay release, compila con `cargo build --release --bin buffy` o lanza el workflow «Release» a mano. Los instaladores aceptan `--binary /ruta/buffy` y `--version vX.Y.Z`.

Cada dispositivo guarda su configuración en `~/.config/buffy/` (Linux y Termux, o `$XDG_CONFIG_HOME/buffy/`) o `%APPDATA%\buffy\` (Windows): `config.toml`, `identity` (clave privada, 0600), `relay_host_key.pub` (pin del relay) y, si se usa Telegram, `telegram.toml` y `telegram.session`.

## 1. Relay en el VPS (lo hace Buffy por SSH)

El relay corre en `185.93.69.221` (Ubuntu 24.04) con systemd. El chat de código **no** se conecta al VPS; el script está pensado para que lo ejecute Buffy por SSH como root.

```bash
# desde la máquina de Buffy, en la raíz del repo
scp deploy/install-relay.sh buffy-linux-x86_64 root@185.93.69.221:/tmp/
ssh root@185.93.69.221 'bash /tmp/install-relay.sh --binary /tmp/buffy-linux-x86_64'
```

Si la release ya existe, el script puede descargar el binario él mismo:

```bash
scp deploy/install-relay.sh root@185.93.69.221:/tmp/
ssh root@185.93.69.221 'bash /tmp/install-relay.sh --version v0.1.0'
```

`deploy/install-relay.sh` es **idempotente** y hace:

1. Crea el usuario de sistema `buffy-relay` (sin shell, sin login).
2. Instala el binario en `/opt/buffy/buffy` (solo lo sustituye si cambió).
3. Crea `/etc/buffy/relay.toml`, la clave del host `/etc/buffy/relay_host_key` y `/etc/buffy/keys/buffy.pub` con la clave pública incrustada de Buffy; si ya existen, no los pisa. `--buffy-key "ssh-ed25519 AAAA..."` sustituye la clave de Buffy.
4. Instala y arranca `buffy-relay.service` (`Restart=always`, `ProtectSystem=strict`, `NoNewPrivileges`, sin capabilities).
5. Si `ufw` está activo, abre `2222/tcp`. No toca Docker ni Zoraxy.
6. Muestra la huella del host y los comandos para autorizar dispositivos.

Opciones: `--port 2222`, `--buffy-key "..."`, `--version vX.Y.Z`, `--no-start`, `--help`.

Comprobaciones en el VPS:

```bash
systemctl status buffy-relay
journalctl -u buffy-relay -f
/opt/buffy/buffy relay keys --config /etc/buffy/relay.toml
```

Si el proveedor del VPS tiene su propio firewall (panel), hay que permitir `2222/tcp` también allí. El puerto 22 de OpenSSH no se modifica.

## 2. Autorizar dispositivos en el relay

Cada dispositivo está autorizado por su **nombre** y su **clave pública**. En el VPS (Buffy por SSH o Alejandro como root):

```bash
/opt/buffy/buffy relay authorize --config /etc/buffy/relay.toml \
  --name pixel --key "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAA... pixel"

/opt/buffy/buffy relay keys    --config /etc/buffy/relay.toml   # host, claves de Buffy, dispositivos
/opt/buffy/buffy relay revoke  --config /etc/buffy/relay.toml --name pixel
```

- El **nombre** debe coincidir exactamente con `device_name` en el `config.toml` del dispositivo (minúsculas, números, `.`, `_`, `-`).
- `relay authorize` es idempotente: repetir la misma clave no duplica líneas. Guarda las claves en `/etc/buffy/devices/<nombre>.pub`; el relay las relee en cada conexión (no hace falta reiniciar; el archivo debe ser legible por el grupo `buffy-relay`).
- La clave de Buffy como controladora está en `/etc/buffy/keys/buffy.pub`; se pueden añadir más líneas ahí o reinstalar con `--buffy-key`.
- Un dispositivo sin autorizar no puede autenticarse. Una clave autorizada con otro nombre de usuario también se rechaza.

## 3. Android con Termux (aarch64)

1. Instala **Termux** y **Termux:Boot** desde F-Droid (no la versión obsoleta de Play Store). Abre Termux:Boot una vez.
2. Dentro de Termux, copia el repo (o solo `scripts/install-termux.sh`) y ejecuta:

   ```bash
   bash scripts/install-termux.sh --name pixel
   ```

3. El instalador:
   - descarga `buffy-android-aarch64` y lo instala en `$PREFIX/bin/buffy` (o usa `--binary /ruta/buffy`);
   - pide el **permiso de almacenamiento de Android** con `termux-setup-storage` (acepta el diálogo; necesario para `/sdcard/Telegram/Buffy`);
   - crea la configuración y la identidad con el nombre indicado;
   - deja el autostart en `~/.termux/boot/buffy` (`termux-wake-lock` y `buffy connect` al reiniciar el teléfono).
4. Copia la **clave pública** que muestra y autorízala en el relay (sección 2).
5. Arranca el agente ahora (o reinicia el teléfono con Termux:Boot ya abierto):

   ```bash
   buffy
   # o en segundo plano:
   nohup buffy >> ~/.buffy.log 2>&1 &
   ```

6. Recomendado: Ajustes de Android → Batería → sin restricciones para Termux (y «inicio automático» en fabricantes como Xiaomi, Huawei o Samsung) para que el sistema no mate el túnel.

Para ver la clave más tarde: `buffy key`. Para cambiar el nombre, edita `~/.config/buffy/config.toml` (`device_name`) y vuelve a autorizar con `buffy relay authorize` (también puedes revocar el nombre viejo).

## 4. Windows 11 (usuario normal, sin administrador)

1. Descarga `buffy-windows-x86_64.exe` (o el `.zip`) de la última release y guárdalo en una carpeta tuya, por ejemplo `%USERPROFILE%\buffy\buffy.exe`. No hace falta administrador.
2. En PowerShell o CMD, dentro de esa carpeta:

   ```powershell
   .\buffy.exe key --name pc-casa
   ```

   Copia la línea de **Clave pública** y autorízala en el relay (sección 2).
3. Arranca el agente:

   ```powershell
   .\buffy.exe
   ```

   Reintenta solo si se corta la conexión. Para dejarlo en segundo plano sin ventana: `Start-Process -WindowStyle Hidden "$env:USERPROFILE\buffy\buffy.exe"`, o crea una tarea programada **de usuario** (Programador de tareas → «Al iniciar sesión» → `%USERPROFILE%\buffy\buffy.exe`, sin privilegios elevados).
4. Windows Defender puede pedir confirmación la primera vez (binario sin firma). Acepta solo si lo descargaste de tu propio repositorio.
5. La configuración queda en `%APPDATA%\buffy\`. Los comandos de `buffy exec pc-casa -- ...` se ejecutan con `cmd.exe /C`; las rutas remotas SFTP son las de Windows (por ejemplo `C:\Users\Alejandro\...` o `/C:/Users/Alejandro/...`).

## 5. Linux x86_64

```bash
bash scripts/install-linux.sh --name portatil
```

- Instala en `~/.local/bin/buffy` (sin `sudo`), crea la configuración e identidad y, si hay systemd de usuario, activa `buffy.service` para que arranque al iniciar sesión.
- Para que arranque tras reiniciar sin sesión abierta, un administrador debe ejecutar una vez `loginctl enable-linger <usuario>`.
- Autoriza la clave pública que muestra el script y arranca con `buffy` o `systemctl --user start buffy`.

## 6. Lo que debe hacer Alejandro (lista corta)

1. Instalar el agente en cada dispositivo (secciones 3, 4 y 5) y conceder el permiso de almacenamiento en Android (`termux-setup-storage`).
2. Pasar a Buffy la clave pública de cada dispositivo (la muestra `buffy key`; no es secreta) o ejecutar él mismo `buffy relay authorize` en el VPS.
3. Dar a Buffy su clave privada SSH (la de `buffy-devices-control`): debe estar en la máquina donde Buffy ejecuta órdenes (`~/.ssh/id_ed25519` o `BUFFY_SSH_KEY`). No se pega en el chat ni se sube al repo.
4. Hacer el login de Telegram una vez en el teléfono: `api_id`/`api_hash` de <https://my.telegram.org> y `buffy telegram login ...`, escribiendo el código (y la contraseña de dos pasos si la tiene) en el teléfono. Ver [TELEGRAM.md](TELEGRAM.md).
5. Publicar los binarios (si no lo hizo antes): `git tag v0.1.0 && git push origin v0.1.0` y esperar a que termine el workflow «Release». Sin release, hay que pasar el binario con `--binary`.
6. Aceptar los permisos de Android/Windows (almacenamiento, Defender) y, si quiere, quitar la optimización de batería de Termux.
