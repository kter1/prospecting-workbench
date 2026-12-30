mod adapters;
mod catalog;
mod commands;
mod dates;
mod db;
mod error;
#[cfg(test)]
mod eval_fixtures;
mod jobs;
mod local_model;
mod matcher;
mod models;
#[cfg(feature = "native-e2e")]
mod native_test;
mod overture;
mod photon;
mod pilot;
mod private_storage;
mod projects;
mod public_claims;
mod qualification;
mod regions;
mod research;
mod reviews;
mod safety;
mod search_run;
mod signals;
mod technology;
mod wikidata;
mod workflow;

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

#[tauri::command]
fn open_public_url(url: String) -> AppResult<()> {
    let url = url::Url::parse(&url)?;
    safety::validate_url(&url)?;
    open::that_detached(url.as_str())?;
    Ok(())
}

#[derive(Clone)]
struct AppState {
    database: Arc<Mutex<Connection>>,
    project_id: String,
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
        let connection = self.connection().ok()?;
        let _ = projects::reuse_page(&connection, account_id, url.as_str());
        db::cached_page(&connection, account_id, url.as_str())
            .ok()
            .flatten()
    }

    fn store_page(&self, account_id: &str, url: &url::Url, page: &safety::FetchResult) {
        if let Ok(connection) = self.connection() {
            if db::store_page(&connection, account_id, url.as_str(), page).is_ok() {
                let _ = projects::share_page(&connection, account_id, url.as_str());
            }
        }
    }
}

/// Where search-run progress goes. The desktop app emits it to the window;
/// headless evaluation records it. Searching never needs the window itself.
type ProgressSink = Arc<dyn Fn(&SearchRunProgress) + Send + Sync>;

fn window_progress_sink(app: &AppHandle, state: &AppState) -> ProgressSink {
    let event = state.event("search-run-progress");
    let app = app.clone();
    let state = state.clone();
    let last = Mutex::new(HashMap::<String, Vec<u8>>::new());
    Arc::new(move |progress| {
        let mut update = progress.clone();
        let count = progress.researched_count;
        // Send the first results immediately, then only changed rows on ranking
        // boundaries. A periodic snapshot recovers from missed webview events.
        if progress.candidate_count <= 60
            && !progress.finished
            && (count == 0 || (count - 1) % progress.result_limit.clamp(1, 5) == 0)
        {
            if let Ok(c) = state.connection() {
                if let (Ok(run), Ok(mut previous)) =
                    (db::get_search_overview(&c, &progress.id), last.lock())
                {
                    for row in run.accounts.into_iter().filter(|_| run.page.is_none()) {
                        if let Ok(bytes) = serde_json::to_vec(&row) {
                            if previous.get(&row.account.id) != Some(&bytes) {
                                previous.insert(row.account.id.clone(), bytes);
                                update.changed.push(row);
                            }
                        }
                    }
                }
            }
        }
        let _ = app.emit(&event, &update);
    })
}

impl AppState {
    fn event(&self, name: &str) -> String {
        format!("{name}:{}", self.project_id)
    }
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
        .no_proxy()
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
    client_builder().build()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    #[cfg(feature = "native-e2e")]
    let builder = native_test::configure(builder);
    builder
        .setup(|app| {
            #[cfg(feature = "native-e2e")]
            let state = native_test::state(app)?;
            #[cfg(not(feature = "native-e2e"))]
            let state = {
                let app_data_dir = app.path().app_data_dir()?;
                private_storage::directory(&app_data_dir)?;
                let client = build_client()?;
                AppState {
                    database: Arc::new(Mutex::new(Connection::open_in_memory()?)),
                    project_id: "default".into(),
                    fetcher: Arc::new(research::PublicFetcher {
                        client: client.clone(),
                    }),
                    client,
                    local_client: build_local_client()?,
                    app_data_dir,
                    robots: Arc::default(),
                }
            };
            let workspace = projects::Workspace::new(state.app_data_dir.clone(), state)?;
            let handles = workspace.states()?;
            app.manage(workspace);
            for state in handles {
                let resumable = db::running_search_run_ids(&*state.connection()?)?;
                for id in resumable {
                    commands::launch_search(app.handle().clone(), state.clone(), id);
                }
                let background = state.clone();
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let _ = jobs::process_pending_jobs(background).await;
                    let _ = jobs::process_pending_generation_jobs(state, handle).await;
                });
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "main" && matches!(event, tauri::WindowEvent::Destroyed) {
                window.app_handle().exit(0);
            }
        })
        .invoke_handler(tauri::generate_handler![
            open_public_url,
            #[cfg(feature = "native-e2e")]
            native_test::e2e_report,
            projects::list_projects,
            projects::save_project,
            reviews::review_prospects,
            reviews::export_usable,
            workflow::inbox,
            workflow::save_notes,
            workflow::read_activity,
            workflow::set_schedule,
            workflow::run_due,
            workflow::prospect_detail,
            workflow::validate_outreach,
            commands::resume_search,
            commands::pause_search,
            commands::get_search_page,
            commands::restore_backup_path,
            commands::import_for_search,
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
