//! Cache mémoire du processus : repli de développement et doublure de test du cache Redis.

use super::ports::ImageCache;
use async_trait::async_trait;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct MemoryImageCache {
    values: Mutex<HashMap<String, (String, Instant)>>,
    locks: Mutex<HashMap<String, (String, Instant)>>,
    /// Simule une panne (tests).
    failing: Mutex<Option<String>>,
}

impl MemoryImageCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn fail_with(&self, message: Option<&str>) {
        *self.failing.lock().unwrap() = message.map(str::to_string);
    }

    /// Vide le cache, comme un redémarrage de Redis.
    pub fn flush(&self) {
        self.values.lock().unwrap().clear();
        self.locks.lock().unwrap().clear();
    }

    fn check(&self) -> Result<(), String> {
        match &*self.failing.lock().unwrap() {
            Some(message) => Err(message.clone()),
            None => Ok(()),
        }
    }
}

#[async_trait]
impl ImageCache for MemoryImageCache {
    fn kind(&self) -> &'static str {
        "memory"
    }

    async fn get(&self, key: &str) -> Result<Option<String>, String> {
        self.check()?;
        let mut values = self.values.lock().unwrap();
        match values.get(key) {
            Some((value, expires)) if *expires > Instant::now() => Ok(Some(value.clone())),
            Some(_) => {
                values.remove(key);
                Ok(None)
            }
            None => Ok(None),
        }
    }

    async fn set(&self, key: &str, value: &str, ttl: Duration) -> Result<(), String> {
        self.check()?;
        self.values
            .lock()
            .unwrap()
            .insert(key.into(), (value.into(), Instant::now() + ttl));
        Ok(())
    }

    async fn try_lock(&self, key: &str, owner: &str, ttl: Duration) -> Result<bool, String> {
        self.check()?;
        let mut locks = self.locks.lock().unwrap();
        let now = Instant::now();
        if locks.get(key).is_some_and(|(_, expires)| *expires > now) {
            return Ok(false);
        }
        locks.insert(key.into(), (owner.into(), now + ttl));
        Ok(true)
    }

    async fn unlock(&self, key: &str, owner: &str) -> Result<(), String> {
        let mut locks = self.locks.lock().unwrap();
        if locks.get(key).is_some_and(|(o, _)| o == owner) {
            locks.remove(key);
        }
        Ok(())
    }
}
