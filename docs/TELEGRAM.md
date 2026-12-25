# Telegram: buscar y descargar series

`buffy telegram ...` usa un cliente MTProto en Rust ([grammers](https://crates.io/crates/grammers)) con la **cuenta de usuario de Alejandro** (no un bot). Hay dos formas de usarlo:

- **En el dispositivo** (recomendado para el login): `buffy telegram login`, `status`, `chats`, `search`, `download`.
- **A través del túnel desde Buffy**: `buffy telegram <dispositivo> <orden>` ejecuta la orden dentro del dispositivo; la sesión y los archivos se quedan allí.

## Datos que aporta Alejandro (una sola vez, en el dispositivo)

1. Entra en <https://my.telegram.org> → «API development tools» con su cuenta y crea una aplicación. Obtiene **`api_id`** (número) y **`api_hash`** (cadena). Son secretos: no se escriben en el chat ni en el repo.
2. En el dispositivo (Termux, PowerShell o shell), ejecuta:

   ```bash
   buffy telegram login --api-id 1234567 --api-hash <api_hash> --phone +34XXXXXXXXX
   ```

   - Telegram envía un **código** a la app (o por SMS). El comando lo pide en la consola del dispositivo (`Código: `). Si la cuenta tiene **verificación en dos pasos**, pide también la contraseña (con su pista). El código y la contraseña se escriben **solo en el dispositivo**; nunca por el chat.
   - Al terminar, la sesión queda en `~/.config/buffy/telegram.session` y los datos en `~/.config/buffy/telegram.toml` (permisos 0600; en Windows, `%APPDATA%\buffy\`). No hace falta repetir el login en cada arranque.
   - El archivo de sesión equivale a la sesión de Telegram: no se comparte ni se sube al repo.
   - Sin `--phone`, el comando lo pregunta de forma interactiva. Las órdenes posteriores no necesitan `--api-id`/`--api-hash` (se leen de `telegram.toml`).
3. En Android: `termux-setup-storage` y aceptar el permiso (el instalador ya lo intenta) para escribir en `/sdcard/Telegram/Buffy`.

> El login es interactivo. Hazlo directamente en el dispositivo; si lo lanzas por el túnel (`buffy telegram pixel login ...`), el código viajaría por la conexión de Buffy, así que no se recomienda.

## Órdenes

```bash
buffy telegram status                       # ¿hay sesión? ¿con qué cuenta?
buffy telegram chats --limit 30             # nombres y @usuarios de los chats

# Buscar archivos por texto (documentos y vídeos; --all-media incluye fotos)
buffy telegram search "Breaking Bad" --chat all --limit 10
buffy telegram search "Breaking Bad" --chat saved

# Buscar y descargar a /sdcard/Telegram/Buffy/<serie>/
buffy telegram download "Breaking Bad" --name "Breaking Bad (2008)"
buffy telegram download "Breaking Bad" --chat @un_canal --name "Breaking Bad" --limit 30
buffy telegram download "Breaking Bad" --dry-run       # solo listar, sin descargar
buffy telegram download "Breaking Bad" --force         # volver a descargar aunque exista

# Desde Buffy, a través del túnel (en el teléfono "pixel"):
buffy telegram pixel download "Breaking Bad" --name "Breaking Bad"
buffy telegram pixel download "Breaking Bad" --chat saved --to /sdcard/Telegram/Buffy
```

| Opción | Significado |
|---|---|
| `--chat all\|saved\|@usuario` | Dónde buscar: todos los chats (búsqueda global), Mensajes guardados o un usuario/canal público. Por defecto `all`. |
| `--to <carpeta>` | Carpeta base de destino. Por defecto `/sdcard/Telegram/Buffy` en Android y `~/Telegram/Buffy` en Windows/Linux. |
| `--name <nombre>` | Nombre de la subcarpeta; por defecto, el texto buscado. |
| `--limit N` | Máximo de archivos a descargar (por defecto 20). |
| `--scan N` | Máximo de mensajes a revisar en la búsqueda de `download` (por defecto 200). |
| `--all-media` | Incluir también fotos (por defecto solo documentos/vídeos). |
| `--dry-run` | Lista lo que se descargaría, sin descargar. |
| `--force` | Descarga aunque el archivo ya exista en destino. |

## Comportamiento de la descarga

- Crea `<destino>/<nombre limpio>/` automáticamente. El nombre se sanea (sin `/ \ : * ? " < > |` ni caracteres de control; se recorta a 140 caracteres; se evitan nombres reservados de Windows).
- Si el archivo ya existe con el mismo nombre, se omite (salvo `--force`), así Buffy puede repetir la orden sin duplicar.
- Descarga a `.nombre.part` y lo renombra al terminar; un corte deja un `.part` que no se confunde con el archivo final.
- Los archivos se descargan en serie (más estable en datos móviles y respeta los límites de FloodWait de Telegram).
- Los límites de tamaño son los de la cuenta de Alejandro en Telegram (normalmente 2 GB por archivo con cuenta gratuita; 4 GB con Premium). La velocidad depende de la conexión del teléfono.
- La búsqueda global de Telegram no siempre indexa todos los archivos: si no aparece una serie, prueba `--chat saved`, `--chat @canal`, o busca por otra palabra del nombre.
- `buffy telegram ...` devuelve código 0 si todo fue bien, 1 si hubo errores (por ejemplo, archivos que fallaron) y 2 si la línea de órdenes es inválida.

## Flujo del objetivo principal

> Alejandro: «Buffy, descarga Breaking Bad en mi teléfono».
> Buffy: `buffy devices` → `buffy telegram pixel download "Breaking Bad" --name "Breaking Bad"` → los archivos quedan en `/sdcard/Telegram/Buffy/Breaking Bad/`.
> Buffy comprueba con `buffy exec pixel -- ls -la "/sdcard/Telegram/Buffy/Breaking Bad"` o `buffy ls "pixel:/sdcard/Telegram/Buffy/Breaking Bad"`.

## Problemas frecuentes

| Síntoma | Solución |
|---|---|
| «faltan api_id y api_hash» | Ejecuta el login en el dispositivo con `--api-id`, `--api-hash` y `--phone`. |
| «No hay sesión de Telegram en este dispositivo» | Ejecuta `buffy telegram login ...` en el dispositivo y escribe el código allí. |
| No se encontraron archivos | Prueba `--chat saved` o `--chat @canal`, o busca por otra palabra. |
| «no se pudo crear la carpeta /sdcard/...» | En Android: `termux-setup-storage` y aceptar el permiso de almacenamiento. |
| La sesión caducó o se cerró en otro dispositivo | Repite `buffy telegram login` en el dispositivo. |
| Error de FloodWait o de red | Espera unos minutos y repite la orden; los archivos ya descargados se omiten. |
