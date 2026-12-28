//! Only the isolated native test bundle can run these drivers. The default
//! path stays offline. The live path needs an explicit, disposable workspace.
use super::*;

fn live_phase() -> Option<&'static str> {
    if std::env::var("PROSPECTOR_NATIVE_LIVE").as_deref() != Ok("1") {
        return None;
    }
    match std::env::var("PROSPECTOR_LIVE_PHASE").as_deref() {
        Ok("import") => Some("import"),
        Ok("research") => Some("research"),
        Ok("resume") => Some("resume"),
        Ok("diagnostic") => Some("diagnostic"),
        Ok("snapshot") => Some("snapshot"),
        _ => None,
    }
}

// Freeze the same read the desktop receives, before releasing its project
// lock. Polling the database after the browser paints can miss a check.
pub(crate) fn pin_page(
    state: &AppState,
    c: &Connection,
    run: &SearchRun,
    request: &SearchPageRequest,
) -> AppResult<()> {
    if !matches!(live_phase(), Some("resume" | "diagnostic"))
        || request.view != "shortlist"
        || request.audience != "original"
        || request.offset != 0
        || !request.filter.is_empty()
    {
        return Ok(());
    }
    let (Some(root), Some(page)) = (state.app_data_dir.parent(), run.page.as_ref()) else {
        return Ok(());
    };
    let a = &page.original;
    for (label, ready) in [
        ("early", a.discovered >= 2000 && a.qualified >= 50),
        (
            "checkpoint",
            a.confirmed >= 2000 && a.qualified >= 60 || run.status == "complete",
        ),
    ] {
        let path = root.join(format!("ranked-{label}.sqlite3"));
        if !ready || path.exists() {
            continue;
        }
        let staging = root.join(format!("ranked-{label}-{}.part", uuid::Uuid::new_v4()));
        c.execute("VACUUM main INTO ?1", [staging.to_string_lossy()])?;
        std::fs::rename(staging, &path)?;
    }
    Ok(())
}

fn qwen_enabled() -> bool {
    live_phase().is_none() && std::env::var("PROSPECTOR_NATIVE_QWEN").as_deref() == Ok("1")
}

pub(super) fn state(app: &tauri::App) -> Result<AppState, Box<dyn std::error::Error>> {
    if app.config().identifier != "org.prospectingworkbench.nativetest" || !cfg!(debug_assertions) {
        return Err("Native workflow tests require the isolated debug identifier.".into());
    }
    let root = std::path::PathBuf::from(std::env::var("PROSPECTOR_TEST_ROOT")?).canonicalize()?;
    let live = live_phase().is_some();
    let app_data_dir = if live {
        if root.parent() != Some(std::env::temp_dir().canonicalize()?.as_path())
            || !root
                .file_name()
                .is_some_and(|s| s.to_string_lossy().starts_with("prospector-live-"))
            || !root.join(".native-test").is_file()
            || root.join("workspace").is_symlink()
        {
            return Err("Live test requires its own temporary directory.".into());
        }
        root.join("workspace")
    } else {
        let dir = tempfile::Builder::new()
            .prefix("prospector-native-")
            .tempdir_in(root)?;
        let path = dir.path().join("workspace");
        app.manage(dir);
        path
    };
    std::fs::create_dir_all(&app_data_dir)?;
    // Never enable model calls in the live discovery benchmark.
    let offline = Client::builder()
        .proxy(reqwest::Proxy::all("http://127.0.0.1:0")?)
        .timeout(Duration::from_millis(300))
        .build()?;
    let client = if live {
        build_client()?
    } else {
        offline.clone()
    };
    let fetcher: Arc<dyn research::Fetcher> = if live {
        Arc::new(research::PublicFetcher {
            client: client.clone(),
        })
    } else {
        Arc::new(Fixture)
    };
    Ok(AppState {
        database: Arc::new(Mutex::new(Connection::open_in_memory()?)),
        project_id: "default".into(),
        client,
        local_client: if qwen_enabled() {
            build_local_client()?
        } else {
            offline
        },
        app_data_dir,
        robots: Arc::default(),
        fetcher,
    })
}

struct Fixture;
#[async_trait::async_trait]
impl research::Fetcher for Fixture {
    async fn fetch(&self, url: url::Url) -> AppResult<safety::FetchResult> {
        let (title, text) = match (url.host_str(), url.path()) {
            (_, "/robots.txt") => ("Robots", "User-agent: *\nAllow: /"),
            (Some("libertyplumbing.example"), "/") => (
                "Liberty Plumbing",
                concat!(
                    "Liberty Plumbing is a plumbing company in Philadelphia, Pennsylvania, United States.\n",
                    "We offer 24/7 emergency plumbing service across Philadelphia.\n",
                    "Call now and a licensed plumber will be on the way.\n",
                    "Book an appointment with our office today.\n",
                    "Email dispatch@libertyplumbing.example"
                ),
            ),
            (Some("harborfilms.example"), "/") => (
                "Harbor Films",
                concat!(
                    "Harbor Films is a television production company in Los Angeles, California, United States.\n",
                    "We produce original television series and develop scripted TV pilots.\n",
                    "Queries regarding screenplays for film and television are accepted via email only.\n",
                    "Include your logline in the body of the email. No attachments.\n",
                    "Queries@harborfilms.example"
                ),
            ),
            _ => return Err(AppError::Message("Source returned HTTP 404 Not Found.".into())),
        };
        Ok(safety::FetchResult {
            final_url: url,
            title: title.into(),
            text: text.into(),
            links: vec![],
            etag: None,
            modified_at: None,
            cached_at: None,
            tv_form: None,
            contact_blocks: None,
            technologies: vec![],
        })
    }
}

pub(super) fn configure(builder: tauri::Builder<tauri::Wry>) -> tauri::Builder<tauri::Wry> {
    // Run on every navigation, including a project switch. A page-finished
    // callback can miss a reload while the previous webview is being torn down.
    let driver = match live_phase() {
        Some(phase) => format!(
            "window.__PROSPECTOR_LIVE__ = {};\n{}",
            serde_json::json!({
                "phase": phase,
                "geography": std::env::var("PROSPECTOR_LIVE_GEOGRAPHY").unwrap_or_else(|_| "United States".to_owned()),
                "query": std::env::var("PROSPECTOR_LIVE_QUERY").unwrap_or_default()
            }),
            include_str!("../../scripts/native-live.js")
        ),
        None => include_str!("../../scripts/native-flow.js").to_owned(),
    };
    builder.plugin(
        tauri::plugin::Builder::<tauri::Wry>::new("native-flow")
            .js_init_script(driver)
            .build(),
    )
}

#[tauri::command]
pub(crate) fn e2e_report(app: AppHandle, message: String, status: String) -> bool {
    eprintln!("NATIVE {status} {message}");
    match status.as_str() {
        "pass" => app.exit(0),
        "restart" if live_phase().is_some() => app.exit(0),
        "step" => (),
        _ => app.exit(1),
    }
    qwen_enabled()
}
