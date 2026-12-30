//! Cache Redis **non durable** des résultats d'images : aucune donnée de référence n'y réside, sa perte est sans conséquence autre
//! qu'une reconstruction progressive. Le mot de passe ne figure jamais dans les erreurs ni les journaux.

use async_trait::async_trait;
use deployer_application::images::ImageCache;
use redis::aio::ConnectionManager;
use std::time::Duration;
use tokio::sync::OnceCell;

pub struct RedisImageCache {
    client: redis::Client,
    connection: OnceCell<ConnectionManager>,
    prefix: String,
}

/// Retire toute information d'authentification d'un message d'erreur.
fn scrub(error: redis::RedisError, url: &str) -> String {
    let mut message = error.to_string();
    if let Ok(parsed) = url::Url::parse(url) {
        if let Some(password) = parsed.password() {
            message = message.replace(password, "***");
        }
    }
    format!("Redis : {message}")
}

impl RedisImageCache {
    /// `url` : `redis://[:mot-de-passe@]hôte:6379/0` ou `rediss://…`. La connexion est ouverte à la première utilisation : un Redis
    /// indisponible au démarrage ne bloque ni ne fait échouer le service.
    pub fn new(url: &str, prefix: &str) -> Result<Self, String> {
        let client = redis::Client::open(url).map_err(|e| scrub(e, url))?;
        Ok(Self {
            client,
            connection: OnceCell::new(),
            prefix: prefix.to_string(),
        })
    }

    async fn connection(&self) -> Result<ConnectionManager, String> {
        let url = self.client.get_connection_info().addr().to_string();
        self.connection
            .get_or_try_init(|| async {
                tokio::time::timeout(Duration::from_secs(3), self.client.get_connection_manager())
                    .await
                    .map_err(|_| format!("Redis : connexion à {url} expirée"))?
                    .map_err(|e| {
                        format!("Redis : {}", e.detail().unwrap_or("connexion impossible"))
                    })
            })
            .await
            .cloned()
    }

    fn key(&self, key: &str) -> String {
        format!("{}{key}", self.prefix)
    }
}

#[async_trait]
impl ImageCache for RedisImageCache {
    fn kind(&self) -> &'static str {
        "redis"
    }

    async fn get(&self, key: &str) -> Result<Option<String>, String> {
        let mut connection = self.connection().await?;
        redis::cmd("GET")
            .arg(self.key(key))
            .query_async(&mut connection)
            .await
            .map_err(|e| format!("Redis : {}", e.detail().unwrap_or("lecture impossible")))
    }

    async fn set(&self, key: &str, value: &str, ttl: Duration) -> Result<(), String> {
        let mut connection = self.connection().await?;
        redis::cmd("SET")
            .arg(self.key(key))
            .arg(value)
            .arg("PX")
            .arg(ttl.as_millis() as u64)
            .query_async::<()>(&mut connection)
            .await
            .map_err(|e| format!("Redis : {}", e.detail().unwrap_or("écriture impossible")))
    }

    async fn try_lock(&self, key: &str, owner: &str, ttl: Duration) -> Result<bool, String> {
        let mut connection = self.connection().await?;
        let reply: Option<String> = redis::cmd("SET")
            .arg(self.key(key))
            .arg(owner)
            .arg("NX")
            .arg("PX")
            .arg(ttl.as_millis() as u64)
            .query_async(&mut connection)
            .await
            .map_err(|e| format!("Redis : {}", e.detail().unwrap_or("verrou impossible")))?;
        Ok(reply.is_some())
    }

    async fn unlock(&self, key: &str, owner: &str) -> Result<(), String> {
        let mut connection = self.connection().await?;
        // Libération conditionnelle : on ne retire que son propre verrou.
        let script = redis::Script::new(
            "if redis.call('get', KEYS[1]) == ARGV[1] then return redis.call('del', KEYS[1]) else return 0 end",
        );
        script
            .key(self.key(key))
            .arg(owner)
            .invoke_async::<i64>(&mut connection)
            .await
            .map(|_| ())
            .map_err(|e| {
                format!(
                    "Redis : {}",
                    e.detail().unwrap_or("déverrouillage impossible")
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_mot_de_passe_n_apparait_pas_dans_les_erreurs() {
        let error = redis::RedisError::from((
            redis::ErrorKind::Io,
            "connexion",
            "secret123 refusé".to_string(),
        ));
        let message = scrub(error, "redis://:secret123@redis:6379/0");
        assert!(!message.contains("secret123"), "{message}");
    }

    #[test]
    fn refuse_une_url_invalide_sans_la_reproduire() {
        let error = RedisImageCache::new("http://:secret123@host", "p:")
            .err()
            .unwrap();
        assert!(!error.contains("secret123"), "{error}");
    }

    #[tokio::test]
    async fn un_redis_injoignable_est_une_erreur_et_non_un_resultat() {
        let cache = RedisImageCache::new("redis://127.0.0.1:1/0", "t:").unwrap();
        assert!(cache.get("k").await.is_err());
        assert!(cache.set("k", "v", Duration::from_secs(1)).await.is_err());
    }
}
