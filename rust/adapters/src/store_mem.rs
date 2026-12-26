use async_trait::async_trait;
use deployer_application::{AppError, RunStore};
use deployer_domain::Run;
use std::sync::Mutex;

#[derive(Default)]
pub struct MemRunStore(Mutex<Vec<Run>>);

#[async_trait]
impl RunStore for MemRunStore {
    async fn save(&self, run: &Run) -> Result<(), AppError> {
        let mut v = self.0.lock().unwrap();
        v.retain(|r| r.id != run.id);
        v.push(run.clone());
        Ok(())
    }
    async fn get(&self, id: &str) -> Result<Option<Run>, AppError> {
        Ok(self.0.lock().unwrap().iter().find(|r| r.id == id).cloned())
    }
    async fn resumable(&self) -> Result<Vec<Run>, AppError> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.status == deployer_domain::RunStatus::Running && r.resume.is_some())
            .cloned()
            .collect())
    }
    async fn list(&self, limit: usize) -> Result<Vec<Run>, AppError> {
        let mut v = self.0.lock().unwrap().clone();
        v.sort_by_key(|r| std::cmp::Reverse(r.started_at));
        v.truncate(limit);
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deployer_domain::{Run, Trigger};

    #[tokio::test]
    async fn newest_first_and_replace_on_save() {
        let s = MemRunStore::default();
        let t = |h| chrono::DateTime::from_timestamp(1_700_000_000 + h * 3600, 0).unwrap();
        for (id, h) in [("a", 0i64), ("b", 1)] {
            s.save(&Run::new(
                id.into(),
                "p",
                Trigger {
                    kind: "manual".into(),
                    actor: "x".into(),
                },
                t(h),
            ))
            .await
            .unwrap();
        }
        let mut again = Run::new(
            "a".into(),
            "p",
            Trigger {
                kind: "manual".into(),
                actor: "x".into(),
            },
            t(0),
        );
        again.status = deployer_domain::RunStatus::Failed;
        s.save(&again).await.unwrap();
        let l = s.list(10).await.unwrap();
        assert_eq!(
            l.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["b", "a"]
        );
        assert_eq!(
            s.get("a").await.unwrap().unwrap().status,
            deployer_domain::RunStatus::Failed
        );
        assert_eq!(s.list(1).await.unwrap().len(), 1);
    }
}
