use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExecutionPolicy {
    pub connect_timeout: Duration,
    pub idle_timeout: Option<Duration>,
}

impl Default for ExecutionPolicy {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(15),
            idle_timeout: Some(Duration::from_secs(60)),
        }
    }
}

impl ExecutionPolicy {
    #[cfg(feature = "async-transport")]
    pub async fn wait<T, E>(
        self,
        future: impl std::future::Future<Output = Result<T, E>>,
        context: &str,
    ) -> Result<T, crate::Error>
    where
        E: std::fmt::Display,
    {
        let result = match self.idle_timeout {
            Some(timeout) => tokio::time::timeout(timeout, future)
                .await
                .map_err(|_| crate::Error::Limited(format!("{context} (idle timeout)")))?,
            None => future.await,
        };
        result.map_err(|error| crate::Error::Io(format!("{context}: {error}")))
    }
}
