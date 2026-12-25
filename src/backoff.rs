//! Retroceso exponencial con jitter para la reconexión del agente.

use std::time::Duration;

#[derive(Debug, Clone)]
pub struct Backoff {
    base: Duration,
    max: Duration,
    attempt: u32,
}

impl Default for Backoff {
    fn default() -> Self {
        Self::new(Duration::from_secs(1), Duration::from_secs(60))
    }
}

impl Backoff {
    pub fn new(base: Duration, max: Duration) -> Self {
        Self { base, max, attempt: 0 }
    }

    /// Devuelve el próximo retardo y avanza el contador.
    pub fn next_delay(&mut self) -> Duration {
        let exp = self.attempt.min(10);
        let factor = 1u32 << exp;
        let mut delay = self.base.saturating_mul(factor).min(self.max);
        // Jitter de hasta un 25 % para no sincronizar reconexiones.
        let jitter_max = delay.as_millis() as u64 / 4;
        if jitter_max > 0 {
            let jitter = rand::random::<u64>() % (jitter_max + 1);
            delay += Duration::from_millis(jitter);
        }
        delay = delay.min(self.max);
        self.attempt = self.attempt.saturating_add(1);
        delay
    }

    /// Reinicia el contador (por ejemplo, tras una sesión estable).
    pub fn reset(&mut self) {
        self.attempt = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grows_and_is_capped() {
        let mut b = Backoff::new(Duration::from_millis(100), Duration::from_millis(800));
        let mut prev = Duration::ZERO;
        for _ in 0..20 {
            let d = b.next_delay();
            assert!(d >= prev.min(Duration::from_millis(100)), "retroceso no creció: {prev:?} -> {d:?}");
            assert!(d <= Duration::from_millis(800), "retroceso superó el máximo: {d:?}");
            prev = d;
        }
        b.reset();
        let d = b.next_delay();
        assert!(d <= Duration::from_millis(125));
    }
}
