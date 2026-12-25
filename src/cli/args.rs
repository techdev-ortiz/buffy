//! Opciones comunes del controlador (submódulo de `cli`).

use std::path::PathBuf;

use clap::Args;

use crate::controller::ControllerOpts;

#[derive(Debug, Args, Clone)]
pub(super) struct CtrlArgs {
    /// Relay host:puerto (env BUFFY_RELAY; por defecto 185.93.69.221:2222)
    #[arg(long, env = "BUFFY_RELAY")]
    relay: Option<String>,
    /// Clave privada de Buffy (env BUFFY_SSH_KEY; por defecto ~/.ssh/id_ed25519)
    #[arg(long, env = "BUFFY_SSH_KEY")]
    key: Option<PathBuf>,
    /// Clave pública del relay (env BUFFY_RELAY_HOST_KEY); si falta, TOFU
    #[arg(long, env = "BUFFY_RELAY_HOST_KEY")]
    relay_host_key: Option<String>,
    /// Directorio de estado del controlador (clave pública del relay aprendida)
    #[arg(long)]
    state_dir: Option<PathBuf>,
}

impl CtrlArgs {
    pub(super) fn opts(&self) -> ControllerOpts {
        ControllerOpts::resolve(self.relay.clone(), self.key.clone(), self.relay_host_key.clone(), self.state_dir.clone())
    }
}
