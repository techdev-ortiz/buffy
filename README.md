# buffy

Túnel SSH inverso para que **Buffy** (la asistente de Alejandro) controle de forma remota sus dispositivos —Android con Termux, Windows 11 sin administrador y Linux x86_64— con solo ejecutar el binario `buffy` en cada uno. Sin abrir puertos en el router y sin depender del `ssh` del sistema: el cliente y el servidor SSH están escritos en Rust con [`russh`](https://crates.io/crates/russh).

Objetivo principal: Alejandro le dice a Buffy «descarga tal serie en mi teléfono», y Buffy busca esa serie en el Telegram de Alejandro, la descarga y la deja ordenada en el teléfono (`/sdcard/Telegram/Buffy/<serie>/`).

> Estado: compila, `cargo test` pasa (20 unitarias + 9 de integración con relay, agente y controlador reales en `127.0.0.1`) y `cargo clippy -D warnings` está limpio. **Falta desplegar el relay en el VPS** (lo hace Buffy por SSH con `deploy/install-relay.sh`) y **publicar los binarios** con el workflow de release.

Código en `src/` (submódulos por carpeta), pruebas en `tests/`, relay en `deploy/`, instaladores en `scripts/`, documentación en `docs/`.

## Cómo funciona

```
  Dispositivo de Alejandro            VPS 185.93.69.221:2222           Buffy (controladora)
 ┌─────────────────────────┐        ┌────────────────────────┐        ┌──────────────────────┐
 │ buffy  (agente)         │  SSH   │ buffy relay run        │  SSH   │ buffy devices        │
 │  clave propia + nombre  │───────▶│  usuario device:<name> │◀───────│ buffy exec ...       │
 │  shell, SFTP, telegram  │ saliente│  usuario buffy         │        │ buffy get/put ...    │
 └─────────────────────────┘        │  multiplexor buffy-*   │        │ buffy telegram <disp>│
                                    └────────────────────────┘        └──────────────────────┘
```

- **Un solo puerto** en el VPS (por defecto `2222/tcp`). El relay es un servidor SSH propio (russh) que solo acepta clave pública y solo permite tres subsistemas internos: `buffy-device@buffy` (el agente se registra con nombre, plataforma, versión y las huellas de claves de Buffy que acepta), `buffy-connect@buffy` (Buffy pide abrir un servicio en un dispositivo) y `buffy-list@buffy` (lista de dispositivos conectados). No ofrece shell, `exec` ni reenvío de puertos a nadie: solo empareja a Buffy con el dispositivo pedido, si está conectado y si el dispositivo autoriza la clave de Buffy.
- **Túnel inverso**: cada dispositivo abre una conexión saliente al arrancar; no hay que abrir puertos en casa. El agente reintenta para siempre con espera exponencial y jitter (cambios de WiFi/datos, suspensión, cortes del VPS).
- **Servicios** por dispositivo: `exec` (comando, stdout/stderr/código de salida y stdin), `shell` (interactiva sin PTY), `sftp` (SFTP v3 real: `ls`, `stat`, `get`, `put`, `mkdir`, `rm`, `rmdir`, `mv`) y `telegram` (`buffy telegram ...` dentro del dispositivo). Protocolo en `src/protocol.rs`: líneas JSON para control y tramas MessagePack con longitud u32 BE para datos.

## Seguridad y claves

- **La única llave que abre el acceso a los dispositivos es la de Buffy.** Está incrustada en el cliente (`src/keys.rs`, `BUFFY_PUBLIC_KEY`) como clave autorizada por defecto y se puede sobrescribir en `config.toml` (`buffy_keys = [...]`):

  ```
  ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIHhSHoGQ5nV5QsRo8Y+t1G/RDQxTnNnpXi8LkHfb6gFv buffy-devices-control
  ```

  La **clave privada** correspondiente no está en este repositorio ni debe escribirse en el chat: vive donde Buffy ejecuta sus comandos (`~/.ssh/id_ed25519` por defecto, o `--key` / `BUFFY_SSH_KEY`).
- **Cada dispositivo tiene su propia identidad**: al primer arranque genera una clave Ed25519 en `<dir de config>/identity` (0600) y se presenta al relay como usuario SSH `device:<nombre>`. `buffy key` muestra la clave pública (no es secreta) para autorizarla en el relay.
- **Doble autorización**: el relay solo deja conectar como `buffy` las claves de `/etc/buffy/keys/buffy.pub`; además el agente solo acepta órdenes si la huella SHA256 de la clave de Buffy está en su lista `buffy_keys` (por defecto, la incrustada). Un controlador autorizado en el relay pero no en el dispositivo es rechazado por el dispositivo.
- **Confianza en el relay**: el agente fija (pin) la clave del host en la primera conexión y la guarda en `<dir de config>/relay_host_key.pub` (TOFU); si cambia, se niega a continuar. Se puede fijar antes con `relay_host_key = "ssh-ed25519 AAAA... buffy-relay"` en `config.toml`. El controlador acepta `--relay-host-key` / `BUFFY_RELAY_HOST_KEY` o hace TOFU en `~/.config/buffy/controller/`.
- **Secretos de Telegram**: `api_id`, `api_hash`, teléfono y la sesión se guardan solo en el dispositivo (`telegram.toml` y `telegram.session`, 0600). No pasan por el relay ni se escriben en el chat.
- **Instalador del relay**: no toca OpenSSH, Docker/Zoraxy ni otros servicios; crea el usuario de sistema `buffy-relay` sin shell, `/etc/buffy` (0640/0750) y un systemd endurecido.
- `.gitignore` excluye `identity`, `relay_host_key`, `telegram.session`, `*.pem`, `.env`, etc. No subas claves privadas al repo.

## Uso desde Buffy

Buffy ejecuta `buffy` en su máquina con su clave privada SSH. Por defecto: relay `185.93.69.221:2222` y clave `~/.ssh/id_ed25519`; se cambia con `--relay`, `--key`, `--relay-host-key`, `--state-dir` o `BUFFY_RELAY`, `BUFFY_SSH_KEY`, `BUFFY_RELAY_HOST_KEY`.

```bash
buffy devices                                   # dispositivos conectados
buffy exec pixel -- ls -la /sdcard/Telegram     # stdout, stderr y código de salida (admite --cwd)
buffy shell portatil                            # shell interactiva (sin PTY)

# SFTP: rutas remotas <dispositivo>:<ruta>
buffy ls   pixel:/sdcard/Telegram/Buffy
buffy get  pixel:/sdcard/Download/foto.jpg ./foto.jpg
buffy put  ./script.sh portatil:/home/alejandro/script.sh
buffy mkdir pixel:/sdcard/Telegram/Buffy/Nueva
buffy mv   pixel:/sdcard/Download/a.pdf /sdcard/Documents/a.pdf
buffy rm   pixel:/sdcard/Download/temporal.zip
buffy rmdir pixel:/sdcard/Download/vacia
```

- `buffy` sin argumentos (o con `--name/--relay/--config`) equivale a `buffy connect`: arranca el agente en ese dispositivo.
- `exec` admite `--cwd <ruta>`; usa `--` antes si el comando empieza por guion.
- `get` crea los directorios locales que falten; `put` necesita la carpeta padre remota (`buffy mkdir`).
- Desde el agente en Android, `exec` añade `$PREFIX/bin` al `PATH` (útil con Termux:Boot).

## Telegram en una línea

```bash
buffy telegram pixel download "Breaking Bad" --name "Breaking Bad (2008)"
# busca (documentos y vídeos, todos los chats por defecto), descarga y deja
# /sdcard/Telegram/Buffy/Breaking Bad (2008)/... en el teléfono
buffy telegram pixel download "Breaking Bad" --chat saved --dry-run   # solo listar
```

Opciones: `--chat all|saved|@usuario`, `--to`, `--name`, `--limit`, `--scan`, `--all-media`, `--dry-run`, `--force`. Si el archivo ya existe se omite; se descarga a `.part` y se renombra al terminar. Datos que aporta Alejandro y limitaciones: [docs/TELEGRAM.md](docs/TELEGRAM.md).

## Compilar, probar y publicar

Requisitos: Rust estable (probado con 1.101). `Cargo.lock` no está en el repo; la primera compilación lo genera.

```bash
cargo build --release --bin buffy     # binario para la plataforma actual
cargo test                            # 20 unitarias + 9 de integración local (sin VPS ni Telegram)
cargo clippy --all-targets -- -D warnings
```

Pruebas de integración (`tests/`): relay, agente y controlador reales en `127.0.0.1`; cubren registro y listado, `exec` con stdin/stdout/stderr/código, SFTP (subida grande, descarga, listado, mkdir, rename, stat, borrado), rechazo de controladores y dispositivos no autorizados, doble autorización, Telegram sin sesión por el túnel, idempotencia de claves y CLI.

Workflows en `.github/workflows/`: `ci.yml` (build, tests y clippy en push a `main` y PR) y `release.yml` (al empujar un tag `v*` publica en GitHub Releases `buffy-linux-x86_64`, `buffy-windows-x86_64.exe`/`.zip` y `buffy-android-aarch64` compilado con cargo-ndk + NDK r27b; `workflow_dispatch` solo genera artifacts). Para publicar: `git tag v0.1.0 && git push origin v0.1.0`. Los instaladores descargan de `https://github.com/techdev-ortiz/buffy/releases/latest/download/<asset>`; sin release, usa `--binary` o compila con cargo (Windows: mingw-w64; Android: `pkg install -y rust clang binutils && cargo build --release --bin buffy` dentro de Termux).

## Lo que falta y quién lo hace

**Ya está y probado en local**: el binario completo (agente, relay, controlador, SFTP, Telegram), instaladores, workflows y documentación.

**Falta desplegar en el VPS** (el chat de código no puede conectarse):

1. Buffy (por SSH a `185.93.69.221`) sube `deploy/install-relay.sh` y el binario Linux x86_64 y ejecuta el script; queda el relay activo en `2222/tcp`. Detalle: [docs/INSTALACION.md](docs/INSTALACION.md).
2. Buffy ejecuta `buffy relay keys` y guarda la huella del host si quiere fijarla en sus dispositivos.
3. Buffy (o Alejandro como root) autoriza cada dispositivo con `buffy relay authorize` usando la clave que muestra `buffy key`.
4. Si el proveedor del VPS tiene firewall propio, abrir `2222/tcp` allí también.

**Lo que tiene que hacer Alejandro** (detalle en [docs/INSTALACION.md](docs/INSTALACION.md#6-lo-que-debe-hacer-alejandro-lista-corta)): instalar el agente en cada dispositivo; pasar a Buffy la clave pública de cada uno (o autorizarla él en el VPS); dar a Buffy su clave privada SSH (la de `buffy-devices-control`, nunca por el chat); hacer el login de Telegram una vez en el teléfono con `api_id`/`api_hash` de <https://my.telegram.org> y el código que le llegue; publicar los binarios con un tag `v0.1.0`; y aceptar los permisos de Android/Windows.
