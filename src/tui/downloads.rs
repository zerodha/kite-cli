//! The instrument list load that the sign-in screen and the sessions after it share.

use crate::instruments::last_publication_cutoff;
use crate::tui::instruments::InstrumentStore;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::watch;
use tokio::task::{AbortHandle, JoinSet};

type Outcome = Result<Arc<InstrumentStore>, String>;

/// Waits for a load without owning it, so a session that ends does not cancel it.
#[derive(Clone)]
pub struct ListLoad(watch::Receiver<Option<Outcome>>);

impl ListLoad {
    /// # Errors
    /// Returns the load's error, or one that says it stopped.
    pub async fn outcome(mut self) -> Outcome {
        match self.0.wait_for(Option::is_some).await {
            Ok(outcome) => outcome.clone().expect("waited for a value"),
            Err(_) => Err("the instrument list load stopped".to_string()),
        }
    }

    fn running(&self) -> bool {
        self.0.borrow().is_none() && self.0.has_changed().is_ok()
    }

    fn failed(&self) -> bool {
        matches!(&*self.0.borrow(), Some(Err(_)))
    }
}

struct Latest {
    /// The publication the load is for.
    publication: u64,
    load: ListLoad,
    task: AbortHandle,
    /// Whether a session has waited for it.
    used: bool,
}

#[derive(Default)]
pub struct Downloads {
    tasks: JoinSet<()>,
    latest: Option<Latest>,
}

impl Downloads {
    /// Runs `load` behind the sign-in screen, unless one is running.
    pub fn start(
        &mut self,
        load: impl Future<Output = Result<InstrumentStore, String>> + Send + 'static,
    ) {
        self.current(now(), load);
    }

    /// The load a new session waits for: the one still running, the one that
    /// finished behind the sign-in screen, or else `load`. A list that a session
    /// already had is loaded again, as the saved one can be newer.
    pub fn for_session(
        &mut self,
        load: impl Future<Output = Result<InstrumentStore, String>> + Send + 'static,
    ) -> ListLoad {
        let latest = self.current(now(), load);
        latest.used = true;
        latest.load.clone()
    }

    fn current(
        &mut self,
        now: u64,
        load: impl Future<Output = Result<InstrumentStore, String>> + Send + 'static,
    ) -> &mut Latest {
        let publication = last_publication_cutoff(now);
        let reusable = self.latest.take_if(|latest| {
            latest.publication == publication
                && (latest.load.running() || !latest.used && !latest.load.failed())
        });
        let latest = reusable.unwrap_or_else(|| {
            if let Some(outdated) = self.latest.take() {
                // It would replace the newer list in the cache.
                outdated.task.abort();
            }
            let (outcome, receiver) = watch::channel(None);
            let task = self.tasks.spawn(async move {
                let _ = outcome.send(Some(load.await.map(Arc::new)));
            });
            Latest {
                publication,
                load: ListLoad(receiver),
                task,
                used: false,
            }
        });
        self.latest.insert(latest)
    }

    /// Cancels the loads left and waits for them to remove their files. The
    /// process exits after an error without dropping its tasks.
    pub async fn cancel(mut self) {
        self.tasks.shutdown().await;
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

#[cfg(test)]
mod tests {
    use super::Downloads;
    use crate::tui::instruments::InstrumentStore;
    use httpmock::{Mock, MockServer};
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    const LIST: &str = r#"{"instrument_token":408065,"tradingsymbol":"INFY","name":"INFOSYS","exchange":"NSE","tick_size":0.05,"lot_size":1,"instrument_type":"EQ","segment":"NSE"}"#;

    async fn late_list(server: &MockServer, status: u16, delay: Duration) -> Mock<'_> {
        server
            .mock_async(|when, then| {
                when.path("/instruments.json");
                then.delay(delay).status(status).body(LIST);
            })
            .await
    }

    /// A load of the instrument list at `server` into a scratch cache.
    fn load_list(
        server: &MockServer,
        cache: &Path,
    ) -> impl Future<Output = Result<InstrumentStore, String>> + Send + 'static {
        let (url, cache) = (server.url("/instruments.json"), cache.to_path_buf());
        async move {
            let uuid = "5b697354-64d2-49c4-a080-6b25475555e3";
            crate::instruments::load_from(&url, Some(&cache), uuid).await
        }
    }

    fn scratch_cache(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kite-list-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("instruments.json")
    }

    /// Stands in for a user who signs in after the list was requested, or gives up.
    async fn requested(list: &Mock<'_>) {
        for _ in 0..200 {
            if list.calls_async().await > 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the list was not requested");
    }

    #[tokio::test]
    async fn the_list_downloads_once_for_the_sign_in_screen_and_every_session() {
        let server = MockServer::start_async().await;
        let list = late_list(&server, 200, Duration::from_secs(1)).await;
        let cache = scratch_cache("shared");
        let mut downloads = Downloads::default();

        downloads.start(load_list(&server, &cache));
        requested(&list).await;
        // The first session's token expires at once.
        let expired = tokio::spawn(downloads.for_session(load_list(&server, &cache)).outcome());
        expired.abort();
        assert!(!cache.exists(), "the download is still running");

        let store = downloads
            .for_session(load_list(&server, &cache))
            .outcome()
            .await;
        assert_eq!(
            store.unwrap().by_token(408_065).unwrap().tradingsymbol,
            "INFY"
        );
        assert_eq!(list.calls_async().await, 1);
        downloads.cancel().await;
        std::fs::remove_dir_all(cache.parent().unwrap()).unwrap();
    }

    #[tokio::test]
    async fn a_list_that_cannot_be_saved_is_still_downloaded_once() {
        let server = MockServer::start_async().await;
        let list = late_list(&server, 200, Duration::ZERO).await;
        let blocker = scratch_cache("unwritable");
        std::fs::create_dir_all(blocker.parent().unwrap()).unwrap();
        std::fs::write(&blocker, "a file where the cache folder belongs").unwrap();
        let cache = blocker.join("instruments.json");
        let mut downloads = Downloads::default();

        downloads.start(load_list(&server, &cache));
        while downloads.latest.as_ref().unwrap().load.running() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let load = downloads.for_session(load_list(&server, &cache));
        assert_eq!(load.outcome().await.unwrap().len(), 1);
        assert_eq!(list.calls_async().await, 1);
        std::fs::remove_dir_all(blocker.parent().unwrap()).unwrap();
    }

    #[tokio::test]
    async fn a_session_downloads_the_list_again_after_the_sign_in_screen_failed_to() {
        let server = MockServer::start_async().await;
        let refused = late_list(&server, 503, Duration::ZERO).await;
        let cache = scratch_cache("failed");
        let mut downloads = Downloads::default();
        downloads.start(load_list(&server, &cache));
        while downloads.latest.as_ref().unwrap().load.running() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }

        refused.delete_async().await;
        late_list(&server, 200, Duration::ZERO).await;
        let load = downloads.for_session(load_list(&server, &cache));
        assert_eq!(load.outcome().await.unwrap().len(), 1);
        std::fs::remove_dir_all(cache.parent().unwrap()).unwrap();
    }

    #[tokio::test]
    async fn cancelling_removes_the_partial_download_before_it_returns() {
        let server = MockServer::start_async().await;
        let list = late_list(&server, 200, Duration::from_secs(5)).await;
        let cache = scratch_cache("cancelled");
        let files = || std::fs::read_dir(cache.parent().unwrap()).map_or(0, Iterator::count);
        let mut downloads = Downloads::default();
        let waiting = downloads.for_session(load_list(&server, &cache));
        requested(&list).await;
        assert_eq!(files(), 1);

        downloads.cancel().await;
        assert_eq!(files(), 0);
        assert!(waiting.outcome().await.is_err());
        std::fs::remove_dir_all(cache.parent().unwrap()).unwrap();
    }

    fn list_of(count: usize) -> InstrumentStore {
        let row: crate::tui::instruments::Instrument = serde_json::from_str(LIST).unwrap();
        InstrumentStore::new(vec![row; count])
    }

    #[tokio::test]
    async fn a_new_session_does_not_get_a_list_that_an_earlier_one_had() {
        let mut downloads = Downloads::default();
        for count in [1, 2] {
            let load = downloads.for_session(async move { Ok(list_of(count)) });
            assert_eq!(load.outcome().await.unwrap().len(), count);
        }
    }

    #[tokio::test]
    async fn a_new_publication_stops_the_load_of_the_one_before() {
        const SEVEN_IST: u64 = 1_791_336_600;
        let mut downloads = Downloads::default();
        let old = downloads
            .current(SEVEN_IST - 1, std::future::pending())
            .load
            .clone();
        let new = downloads
            .current(SEVEN_IST, async { Ok(list_of(1)) })
            .load
            .clone();
        assert_eq!(new.outcome().await.unwrap().len(), 1);
        assert!(old.outcome().await.is_err());
    }
}
