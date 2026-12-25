# Solución de problemas

Tabla común a todos los dispositivos y al relay.

| Síntoma | Causa probable / solución |
|---|---|
| `buffy devices` no muestra el dispositivo | ¿Autorizado en el relay con el **mismo nombre**? ¿Agente corriendo? ¿Puerto 2222 abierto en ufw y en el firewall del proveedor? |
| El agente registra «autenticación rechazada» | La clave pública del dispositivo no está en `/etc/buffy/devices/<nombre>.pub` o el nombre no coincide. Ejecuta `buffy key` en el dispositivo y `buffy relay authorize` en el VPS. |
| «el dispositivo no autoriza la clave de este controlador» | La clave con la que Buffy se conecta no está en `buffy_keys` del dispositivo. Por defecto solo se acepta la clave incrustada de Buffy; usa la clave correcta (`--key`) o añade la tuya a `buffy_keys` en el `config.toml` del dispositivo. |
| «la clave de host de relay no coincide» | Se reinstaló el VPS o cambió `/etc/buffy/relay_host_key`. Comprueba la huella con `buffy relay keys`; si es correcta, borra `relay_host_key.pub` en el dispositivo para volver a aprenderla o fija la nueva línea en `relay_host_key`. |
| `buffy` no arranca tras reiniciar el Android | Termux:Boot instalado y abierto al menos una vez; script en `~/.termux/boot/buffy`; quita la optimización de batería para Termux. |
| «Permission denied» al escribir en `/sdcard` desde Termux | Ejecuta `termux-setup-storage` y acepta el permiso de almacenamiento. |
| El servicio del VPS no arranca | `journalctl -u buffy-relay -n 50 --no-pager`; comprueba el puerto con `ss -ltnp \| grep 2222` y los permisos de `/etc/buffy`. |
| Telegram: falta api_id o no hay sesión | Falta el login en el dispositivo: `buffy telegram login ...` (ver [TELEGRAM.md](TELEGRAM.md)). |
