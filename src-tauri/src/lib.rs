mod adapters;
mod catalog;
mod commands;
mod db;
mod error;
#[cfg(test)]
mod eval_fixtures;
mod jobs;
mod local_model;
mod matcher;
mod models;
mod photon;
mod qualification;
mod regions;
mod research;
mod safety;
mod search_run;
mod signals;
mod technology;
mod wikidata;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use reqwest::redirect::Policy;
use reqwest::Client;
use rusqlite::Connection;
use tauri::{AppHandle, Emitter, Manager};

use crate::error::{AppError, AppResult};
use crate::models::*;

#[derive(Clone)]
struct AppState {
    database: Arc<Mutex<Connection>>,
    /// Reaches public hosts only: its resolver refuses private addresses.
    client: Client,
    /// Reaches the two services the user runs on this machine, Ollama and an
    /// optional SearXNG. Never given a URL that came from fetched content.
    local_client: Client,
    app_data_dir: PathBuf,
    /// Parsed robots files by host, kept in memory for a day. Robots files are
    /// tiny and per-host, so a database round trip would cost more than it saves.
    robots: Arc<Mutex<HashMap<String, (Instant, String)>>>,
    /// How research reaches public pages. Always the safety-checked public
    /// fetcher in the app; tests substitute one that counts requests.
    fetcher: Arc<dyn research::Fetcher>,
}

const ROBOTS_CACHE_TTL: Duration = Duration::from_secs(24 * 60 * 60);

impl research::PageCache for AppState {
    fn robots(&self, host: &str) -> Option<String> {
        let cache = self.robots.lock().ok()?;
        cache
            .get(host)
            .filter(|(stored, _)| stored.elapsed() < ROBOTS_CACHE_TTL)
            .map(|(_, text)| text.clone())
    }

    fn store_robots(&self, host: &str, text: &str) {
        if let Ok(mut cache) = self.robots.lock() {
            cache.insert(host.to_string(), (Instant::now(), text.to_string()));
        }
    }

    fn page(&self, account_id: &str, url: &url::Url) -> Option<safety::FetchResult> {
        db::cached_page(&*self.connection().ok()?, account_id, url.as_str())
            .ok()
            .flatten()
    }

    fn store_page(&self, account_id: &str, url: &url::Url, page: &safety::FetchResult) {
        if let Ok(connection) = self.connection() {
            let _ = db::store_page(&connection, account_id, url.as_str(), page);
        }
    }
}

/// Where search-run progress goes. The desktop app emits it to the window;
/// headless evaluation records it. Searching never needs the window itself.
type ProgressSink = Arc<dyn Fn(&SearchRunProgress) + Send + Sync>;

fn window_progress_sink(app: &AppHandle) -> ProgressSink {
    let app = app.clone();
    Arc::new(move |progress| {
        let _ = app.emit("search-run-progress", progress);
    })
}

impl AppState {
    /// The client for a SearXNG instance: the local one only when the user
    /// configured a loopback URL, the public one for anything else.
    fn searxng_client(&self, configured: &str) -> &Client {
        match url::Url::parse(configured) {
            Ok(endpoint) if adapters::is_loopback_endpoint(&endpoint) => &self.local_client,
            _ => &self.client,
        }
    }

    fn connection(&self) -> AppResult<std::sync::MutexGuard<'_, Connection>> {
        self.database
            .lock()
            .map_err(|_| AppError::Message("The local database lock was poisoned.".into()))
    }
}

fn client_builder() -> reqwest::ClientBuilder {
    Client::builder()
        .user_agent(concat!(
            "ProspectingWorkbenchBot/",
            env!("CARGO_PKG_VERSION"),
            " (+https://github.com/kter1/prospecting-workbench; local desktop research; respects robots.txt)"
        ))
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(20))
}

/// The client for everything on the public internet. Its resolver is the only
/// source of addresses it connects to, so a hostname cannot lead it to a
/// private one. See `safety::PublicOnlyResolver`.
pub(crate) fn build_client() -> reqwest::Result<Client> {
    client_builder()
        .dns_resolver(Arc::new(safety::PublicOnlyResolver::system()))
        .build()
}

/// The client for Ollama and a user-configured SearXNG, both on this machine.
pub(crate) fn build_local_client() -> reqwest::Result<Client> {
    client_builder().no_proxy().build()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .setup(|app| {
            let app_data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&app_data_dir)?;
            let connection = db::open(&app_data_dir.join("prospecting.sqlite3"))?;
            let mut resumable_searches = db::running_search_run_ids(&connection)?;
            let resumable_search = resumable_searches.pop();
            for stale_run in resumable_searches {
                db::finish_search_run(
                    &connection,
                    &stale_run,
                    "cancelled",
                    Some("Interrupted because a newer search was active."),
                )?;
            }
            let client = build_client()?;
            let state = AppState {
                database: Arc::new(Mutex::new(connection)),
                fetcher: Arc::new(research::PublicFetcher {
                    client: client.clone(),
                }),
                client,
                local_client: build_local_client()?,
                app_data_dir,
                robots: Arc::default(),
            };
            let background = state.clone();
            let search_background = state.clone();
            let generation_background = state.clone();
            let search_app = app.handle().clone();
            let generation_app = app.handle().clone();
            app.manage(state);
            tauri::async_runtime::spawn(async move {
                let _ = jobs::process_pending_jobs(background).await;
            });
            tauri::async_runtime::spawn(async move {
                if let Some(run_id) = resumable_search {
                    let sink = window_progress_sink(&search_app);
                    if let Err(error) =
                        search_run::execute_search_run(&search_background, &sink, &run_id).await
                    {
                        if let Ok(connection) = search_background.connection() {
                            let _ = db::finish_search_run(
                                &connection,
                                &run_id,
                                "failed",
                                Some(&error.to_string()),
                            );
                        }
                    }
                }
            });
            tauri::async_runtime::spawn(async move {
                let _ =
                    jobs::process_pending_generation_jobs(generation_background, generation_app)
                        .await;
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::bootstrap_app,
            commands::save_sales_play,
            commands::propose_sales_play,
            commands::interpret_prospecting_query,
            commands::suggest_signal_rules,
            commands::start_search_run,
            commands::get_search_brief,
            commands::list_search_runs,
            commands::get_search_run,
            commands::cancel_search_run,
            commands::import_accounts,
            commands::list_accounts,
            commands::get_prospect_package,
            commands::apply_library_action,
            commands::permanently_delete_accounts,
            commands::research_account,
            commands::get_draft_readiness,
            commands::start_draft_generation,
            commands::set_outcome,
            commands::set_suppression,
            commands::discover_public,
            commands::run_daily_scan,
            commands::list_jobs,
            commands::ollama_health,
            commands::get_searxng_url,
            commands::set_searxng_url,
            commands::export_data,
            commands::export_diagnostics,
            commands::import_data,
            commands::clear_search_history,
            commands::clear_prospects,
            commands::delete_all_data
        ])
        .run(tauri::generate_context!())
        .expect("error while running Prospecting Workbench");
}
