use crate::{Workspace, ollama::Provider};
use rusqlite::{OptionalExtension, Result, TransactionBehavior, params};

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ModelConnection {
    pub endpoint: String,
    pub credential: Option<String>,
}

pub fn is_openrouter_endpoint(endpoint: &str) -> bool {
    reqwest::Url::parse(endpoint).is_ok_and(|url| {
        url.scheme() == "https"
            && url.host_str() == Some("openrouter.ai")
            && url.port_or_known_default() == Some(443)
    })
}

impl Workspace {
    pub fn model_connection(&self) -> Result<Option<ModelConnection>> {
        self.0
            .query_row(
                "SELECT endpoint,credential FROM model_connection WHERE id=1",
                [],
                |r| {
                    Ok(ModelConnection {
                        endpoint: r.get(0)?,
                        credential: r.get(1)?,
                    })
                },
            )
            .optional()
    }
    pub fn new_credential_id(&self) -> Result<String> {
        self.0.query_row(
            "SELECT 'nexmind-model-' || lower(hex(randomblob(16)))",
            [],
            |r| r.get(0),
        )
    }
    pub fn replace_model_connection(
        &mut self,
        expected: Option<&ModelConnection>,
        next: Option<&ModelConnection>,
    ) -> Result<bool> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let stored = tx
            .query_row(
                "SELECT endpoint,credential FROM model_connection WHERE id=1",
                [],
                |r| {
                    Ok(ModelConnection {
                        endpoint: r.get(0)?,
                        credential: r.get(1)?,
                    })
                },
            )
            .optional()?;
        if stored.as_ref() != expected {
            return Ok(false);
        }
        if let Some(config) = next {
            let canonical = Provider::canonical_base(&config.endpoint)
                .map_err(|_| rusqlite::Error::InvalidQuery)?;
            if canonical != config.endpoint {
                return Err(rusqlite::Error::InvalidQuery);
            }
            tx.execute("INSERT INTO model_connection(id,endpoint,credential) VALUES(1,?,?) ON CONFLICT(id) DO UPDATE SET endpoint=excluded.endpoint,credential=excluded.credential", params![canonical,config.credential])?;
        } else {
            tx.execute("DELETE FROM model_connection WHERE id=1", [])?;
        }
        tx.commit()?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn memory_model_requires_the_openrouter_origin() {
        assert!(is_openrouter_endpoint("https://OPENROUTER.ai:443/api/v1"));
        for other in [
            "http://openrouter.ai/api/v1",
            "https://api.openrouter.ai/v1",
            "https://openrouter.ai:444/api/v1",
            "https://openrouter.ai.example/v1",
            "http://127.0.0.1:3425/v1",
        ] {
            assert!(!is_openrouter_endpoint(other), "{other}");
        }
    }
    #[test]
    fn connection_switch_is_conditional_and_canonical() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.sqlite");
        let mut a = Workspace::open(&path)?;
        let mut b = Workspace::open(&path)?;
        let endpoint = Provider::canonical_base("HTTP://LOCALHOST:3425/base/").unwrap();
        assert_eq!(endpoint, "http://localhost:3425/base/v1");
        let conf = ModelConnection {
            endpoint,
            credential: Some(a.new_credential_id()?),
        };
        assert!(a.replace_model_connection(None, Some(&conf))?);
        assert!(!b.replace_model_connection(None, None)?);
        assert_eq!(b.model_connection()?, Some(conf.clone()));
        for url in [
            "http://remote.example",
            "https://user:key@example.org",
            "https://example.org/?secret=x",
            "file:///tmp/key",
        ] {
            assert!(Provider::canonical_base(url).is_err());
        }
        assert_eq!(
            Provider::canonical_base("https://api.example.org/v1/").unwrap(),
            "https://api.example.org/v1"
        );
        assert!(b.replace_model_connection(Some(&conf), None)?);
        assert_eq!(a.model_connection()?, None);
        Ok(())
    }
}
